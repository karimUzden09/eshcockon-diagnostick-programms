use crate::{
    Config, Result,
    emulator::Emulator,
    measure::{self, Measurement},
    store::Store,
    wire::{Decoder, Frame, HOST, STATION},
};
use serialport::{DataBits, FlowControl, Parity, SerialPort, StopBits};
use std::io::{self, ErrorKind};
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

pub(crate) fn open(name: &str) -> serialport::Result<Box<dyn SerialPort>> {
    // Apple's IOSSIOSPEED ioctl is unsupported on pseudo-terminals.
    let pty = cfg!(target_os = "macos")
        && std::fs::canonicalize(name)
            .ok()
            .as_deref()
            .and_then(|path| path.to_str())
            .and_then(|p| p.strip_prefix("/dev/ttys"))
            .is_some_and(|s| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit()));
    serialport::new(name, if pty { 0 } else { 28800 })
        .data_bits(DataBits::Eight)
        .stop_bits(StopBits::Two)
        .parity(Parity::None)
        .flow_control(FlowControl::None)
        .timeout(Duration::from_millis(40))
        .open()
}

struct Cycle {
    seq: u8,
    instant: bool,
    counters: bool,
    ack: Option<u8>,
    got_at: Option<Instant>,
}

struct Worker<'a> {
    cfg: &'a Config,
    db: &'a mut Store,
    stop: &'a AtomicBool,
    next_stop_check: Instant,
    input: Decoder,
    seq: u8,
    samples: u64,
    attempts: u64,
    offline: bool,
}

impl<'a> Worker<'a> {
    fn new(cfg: &'a Config, stop: &'a AtomicBool, db: &'a mut Store) -> Self {
        Self {
            cfg,
            stop,
            db,
            next_stop_check: Instant::now(),
            input: Decoder::default(),
            seq: 0,
            samples: 0,
            attempts: 0,
            offline: false,
        }
    }

    fn running(&mut self) -> Result<bool> {
        if self.stop.load(Ordering::Relaxed) {
            return Ok(false);
        }
        self.db.tick()?;
        if Instant::now() >= self.next_stop_check {
            self.next_stop_check = Instant::now() + Duration::from_millis(500);
            if !self.db.running()? {
                self.stop.store(true, Ordering::Relaxed);
                return Ok(false);
            }
        }
        Ok(true)
    }
    fn wait(&mut self, until: Instant) -> Result<()> {
        while self.running()? {
            let time = until.saturating_duration_since(Instant::now());
            if time.is_zero() {
                break;
            }
            thread::sleep(time.min(Duration::from_millis(50)));
        }
        Ok(())
    }
    fn more(&self) -> bool {
        self.cfg.count.is_none_or(|n| self.attempts < n)
    }
    fn issue(&mut self, ack: bool) -> Frame {
        let f = Frame::request(self.cfg.profile, self.seq, ack);
        self.seq = self.seq.wrapping_add(1);
        f
    }
    fn ingest(&mut self, bytes: &[u8], mut pending: Option<&mut Cycle>) -> Result<()> {
        for &b in bytes {
            let Some(frame) = self.input.push(b) else {
                continue;
            };
            let frame = match frame {
                Err(fault) => {
                    self.db
                        .event(fault.name(), "Повреждённый или прерванный кадр")?;
                    continue;
                }
                Ok(frame) => frame,
            };
            if (frame.to, frame.from) != (HOST, STATION) {
                self.db.foreign_frame()?;
                continue;
            }
            let measurement = match measure::decode(self.cfg.profile, &frame.raw) {
                Ok(value) => value,
                Err(reason) => {
                    self.db.rejected(frame, reason)?;
                    continue;
                }
            };
            let main = matches!(measurement, Measurement::Instant(_));
            if let Some(p) = pending.as_deref_mut() {
                if frame.seq != p.seq && (main || Some(frame.seq) != p.ack) {
                    self.db
                        .event("sequence", "Ответ не соответствует текущему запросу")?;
                    continue;
                }
                let done = if main {
                    &mut p.instant
                } else {
                    &mut p.counters
                };
                if *done {
                    self.db.event("duplicate", "Повтор блока в одном опросе")?;
                    continue;
                }
                *done = true;
                if main {
                    p.got_at = Some(Instant::now());
                }
            }
            self.db.record(frame, measurement)?;
            if main {
                self.samples += 1;
                if self.offline {
                    self.db.event("online", "Приём показаний возобновился")?;
                    self.offline = false;
                }
            }
        }
        Ok(())
    }
    fn incomplete(&mut self) -> Result<()> {
        if self.input.reset() {
            self.db.event("partial", "Не получен конец кадра")?;
        }
        Ok(())
    }
    fn missing(&mut self) -> Result<()> {
        if !self.offline {
            self.db.event(
                "timeout",
                "Нет действительных показаний за интервал ожидания",
            )?;
            self.offline = true;
        }
        Ok(())
    }
    fn demo(&mut self, on_first_pair: impl FnOnce()) -> Result<()> {
        let mut ready = Some(on_first_pair);
        let mut device = Emulator::new(self.cfg);
        while self.more() && self.running()? {
            let start = Instant::now();
            let request = self.issue(false);
            let mut cycle = Cycle::new(request.seq);
            self.attempts += 1;
            let response = device.exchange(&request.encode());
            for chunk in response.chunks(7) {
                self.ingest(chunk, Some(&mut cycle))?;
            }
            if cycle.instant {
                device.exchange(&self.issue(true).encode());
            } else {
                self.missing()?;
            }
            if cycle.instant
                && cycle.counters
                && self.db.caught_up()
                && let Some(send) = ready.take()
            {
                send();
            }
            if self.more() {
                self.wait(start + self.cfg.interval)?;
            }
        }
        Ok(())
    }
    fn passive(&mut self, port: &mut dyn SerialPort) -> Result<io::Result<()>> {
        let mut last_valid = Instant::now();
        let mut last_byte = last_valid;
        let mut buf = [0; 512];
        while self.running()? {
            match read(port, &mut buf) {
                Err(e) => return Ok(Err(e)),
                Ok(n) if n > 0 => {
                    last_byte = Instant::now();
                    let before = self.samples;
                    self.ingest(&buf[..n], None)?;
                    if self.samples != before {
                        last_valid = last_byte;
                    }
                }
                _ => {}
            }
            if last_byte.elapsed() >= self.cfg.timeout {
                self.incomplete()?;
            }
            if last_valid.elapsed() >= self.cfg.timeout {
                self.missing()?;
            }
        }
        Ok(Ok(()))
    }

    // Only the explicit bench mode transmits to a serial port.
    #[cfg(feature = "bench-poll")]
    fn polling(&mut self, port: &mut dyn SerialPort) -> Result<io::Result<()>> {
        let mut buf = [0; 512];
        while self.more() && self.running()? {
            let start = Instant::now();
            let request = self.issue(false);
            self.attempts += 1;
            let mut cycle = Cycle::new(request.seq);
            if let Err(e) = port.write_all(&request.encode()) {
                return Ok(Err(e));
            }
            while self.running()? && start.elapsed() < self.cfg.timeout {
                if cycle.ack.is_none()
                    && cycle.got_at.is_some_and(|t| {
                        t.elapsed() >= Duration::from_secs(1).min(self.cfg.timeout / 3)
                    })
                {
                    // Acknowledge only an accepted data block. No remote output bits.
                    let ack = self.issue(true);
                    if let Err(e) = port.write_all(&ack.encode()) {
                        return Ok(Err(e));
                    }
                    cycle.ack = Some(ack.seq);
                }
                if cycle.ack.is_some() && cycle.counters {
                    break;
                }
                match read(port, &mut buf) {
                    Ok(n) => self.ingest(&buf[..n], Some(&mut cycle))?,
                    Err(e) => return Ok(Err(e)),
                }
            }
            self.incomplete()?;
            if !self.running()? {
                break;
            }
            if !cycle.instant {
                self.missing()?;
            }
            if !cycle.counters {
                self.db
                    .event("no_counters", "Не получен блок накопительных счётчиков")?;
            }
            if self.more() {
                self.wait(start + self.cfg.interval)?;
            }
        }
        Ok(Ok(()))
    }

    fn serial(&mut self, name: &str) -> Result<()> {
        let mut backoff = 1;
        let mut first = true;
        while self.more() && self.running()? {
            let failure = match open(name) {
                Ok(mut port) => {
                    self.db.event("open", &format!("Порт {name} открыт"))?;
                    if first {
                        crate::ready(self.cfg, self.db.run, "порт открыт");
                        first = false;
                    }
                    let before = self.samples;
                    #[cfg(feature = "bench-poll")]
                    let result = if self.cfg.poll {
                        self.polling(port.as_mut())?
                    } else {
                        self.passive(port.as_mut())?
                    };
                    #[cfg(not(feature = "bench-poll"))]
                    let result = self.passive(port.as_mut())?;
                    if self.samples > before {
                        backoff = 1;
                    }
                    match result {
                        Ok(()) => break,
                        Err(e) => e.to_string(),
                    }
                }
                Err(e) => {
                    self.attempts += 1;
                    e.to_string()
                }
            };
            self.incomplete()?;
            self.db.event("io", &format!("{name} · {failure}"))?;
            if first {
                crate::ready(
                    self.cfg,
                    self.db.run,
                    &format!("ожидание порта · {failure}"),
                );
                first = false;
            }
            self.offline = true;
            if self.more() {
                self.wait(Instant::now() + Duration::from_secs(backoff))?;
                backoff = (backoff * 2).min(30);
            }
        }
        Ok(())
    }
}

impl Cycle {
    fn new(seq: u8) -> Self {
        Self {
            seq,
            instant: false,
            counters: false,
            ack: None,
            got_at: None,
        }
    }
}

fn read(port: &mut dyn SerialPort, buf: &mut [u8]) -> io::Result<usize> {
    match port.read(buf) {
        Ok(0) => Err(io::Error::new(ErrorKind::UnexpectedEof, "Порт закрыт")),
        Err(e) if matches!(e.kind(), ErrorKind::TimedOut | ErrorKind::Interrupted) => Ok(0),
        result => result,
    }
}

pub(crate) fn embedded_demo(
    cfg: &Config,
    stop: &AtomicBool,
    db: &mut Store,
    ready: impl FnOnce(),
) -> Result<()> {
    Worker::new(cfg, stop, db).demo(ready)
}

pub(crate) fn collect(cfg: &Config, stop: &AtomicBool, db: &mut Store) -> Result<u64> {
    let mut worker = Worker::new(cfg, stop, db);
    match &cfg.port {
        None => {
            crate::ready(cfg, worker.db.run, "эмулятор");
            worker.demo(|| {})?;
        }
        Some(name) => worker.serial(name)?,
    }
    let saved = worker.samples - worker.db.dropped_samples();
    if cfg.count.is_some() && saved == 0 && !stop.load(Ordering::Relaxed) {
        return Err("Не получено ни одного показания. Проверьте журнал events".into());
    }
    Ok(saved)
}
