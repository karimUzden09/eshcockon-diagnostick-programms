use crate::{Config, Result};
use eshkakon_telemetry::Source;
use std::collections::BTreeMap;
use std::time::Duration;

pub const COLLECTOR: &str = "Сборщик ЭЛЕС-320 · Эшкакон

  eles-collector --demo [--profile A|B] [--db eles-demo.sqlite] [--fault-every N]
  eles-collector --port ПОРТ --profile A|B --db ФАЙЛ
  eles-collector --status|--stop [--profile A|B] [--db ФАЙЛ]

--background    Запуск отдельного фонового процесса. Без флага остановка по Ctrl+C.
--supervise     До трёх перезапусков подряд при сбое непрерывного приёма или демо.
--port          Пассивный приём 28800 8N2, без отправки байтов.
--interval-ms   Интервал опроса. По умолчанию 20000, в демо 1000.
--timeout-ms    Ожидание ответа 5000 мс, в пассивном режиме 65000 мс.
--count N       Завершить после N циклов демо или стендового опроса.
--fault-every N В демо повреждать контрольную сумму каждого N-го блока показаний.
--status        Статистика последнего сеанса профиля, по умолчанию A.
--stop          Запросить остановку профиля в указанной базе.

Профили A и B хранятся отдельно. Для каждого режима нужна своя локальная база.
Калибровка предварительная. Управление оборудованием не реализовано.";

#[cfg(feature = "bench-poll")]
pub const BENCH: &str =
    "--poll          Активный опрос только на изолированном стенде с эмулятором.";

pub const EMULATOR: &str = "Эмулятор ЭЛЕС-320 · только изолированная пара виртуальных портов
  eles-emulator --port ПОРТ --profile A|B [--fault-every N]
Ответ на запросы сборщика в режиме --poll. Остановка по Ctrl+C.
Для проверки без портов достаточно eles-collector --demo.";

#[derive(Debug, PartialEq, Eq)]
pub enum Action {
    Run,
    Background,
    Stop,
    Status,
}

fn take_number(
    options: &mut BTreeMap<String, String>,
    name: &str,
    min: u64,
    max: u64,
) -> Result<Option<u64>> {
    let Some(s) = options.remove(name) else {
        return Ok(None);
    };
    let n = s
        .parse::<u64>()
        .ok()
        .filter(|v| (min..=max).contains(v))
        .ok_or_else(|| format!("{name} ожидает целое число от {min} до {max}"))?;
    Ok(Some(n))
}

pub fn parse(mut args: impl Iterator<Item = String>, emulator: bool) -> Result<(Config, Action)> {
    let mut options = BTreeMap::new();
    while let Some(key) = args.next() {
        let value = match key.as_str() {
            #[cfg(not(feature = "bench-poll"))]
            "--poll" => return Err(
                "Активный опрос отключён в этой сборке. Используйте --demo для проверки без порта."
                    .into(),
            ),
            #[cfg(feature = "bench-poll")]
            "--poll" => String::new(),
            "--demo" | "--status" | "--stop" | "--background" | "--supervise" => String::new(),
            "--port" | "--profile" | "--db" | "--interval-ms" | "--timeout-ms" | "--count"
            | "--fault-every" => args
                .next()
                .filter(|s| !s.is_empty() && !s.starts_with("--"))
                .ok_or_else(|| format!("После {key} нужно значение"))?,
            _ => return Err(format!("Неизвестный параметр {key}. См. --help").into()),
        };
        if options.insert(key.clone(), value).is_some() {
            return Err(format!("Повтор параметра {key}").into());
        }
    }
    let mut cfg = Config::default();
    let source = options.remove("--profile");
    cfg.profile = match source.as_deref() {
        Some("B" | "b") => Source::B,
        None | Some("A" | "a") => Source::A,
        _ => return Err("Профиль A или B".into()),
    };
    let mut action = Action::Run;
    let mut explicit_db = false;
    if !emulator {
        if let Some(s) = options.remove("--db") {
            cfg.db = s.into();
            explicit_db = true;
        }
        if options.remove("--status").is_some() {
            action = Action::Status;
        } else if options.remove("--stop").is_some() {
            action = Action::Stop;
        } else if options.remove("--background").is_some() {
            action = Action::Background;
        }
    }
    if matches!(action, Action::Run | Action::Background) {
        cfg.port = options.remove("--port");
        let demo = !emulator && options.remove("--demo").is_some();
        if demo == cfg.port.is_some() {
            return Err(
                "Выберите один режим. Укажите --demo или явный --port для работы с портом.".into(),
            );
        }
        if !demo && source.is_none() {
            return Err("Укажите профиль порта --profile A или --profile B".into());
        }
        if demo || emulator {
            cfg.fault_every = take_number(&mut options, "--fault-every", 1, u64::MAX)?;
        }
        if !emulator {
            if !demo {
                if !explicit_db {
                    return Err("Для порта укажите отдельный файл --db".into());
                }
                #[cfg(feature = "bench-poll")]
                {
                    cfg.poll = options.remove("--poll").is_some();
                }
                cfg.interval = Duration::from_secs(20);
                cfg.timeout = Duration::from_millis(
                    take_number(&mut options, "--timeout-ms", 100, 3600000)?
                        .unwrap_or(if cfg.poll { 5000 } else { 65000 }),
                );
            }
            if demo || cfg.poll {
                cfg.count = take_number(&mut options, "--count", 1, u64::MAX)?;
                if let Some(ms) = take_number(
                    &mut options,
                    "--interval-ms",
                    if demo { 1 } else { 200 },
                    3600000,
                )? {
                    cfg.interval = Duration::from_millis(ms);
                }
                if cfg.poll && cfg.timeout >= cfg.interval {
                    return Err("Для опроса --timeout-ms должен быть меньше --interval-ms".into());
                }
            }
            cfg.supervise = options.remove("--supervise").is_some();
            if cfg.supervise && (cfg.poll || cfg.count.is_some()) {
                return Err(
                    "Перезапуск доступен только для непрерывного демо и пассивного приёма.".into(),
                );
            }
        }
    }
    if let Some((key, _)) = options.first_key_value() {
        return Err(format!("{key} недоступен в этом режиме").into());
    }
    Ok((cfg, action))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn fail_closed() {
        for args in [
            "",
            "--port COM5",
            "--port COM5 --profile A",
            "--demo --poll",
            "--demo --count 10 --supervise",
            "--port COM1 --profile A --db x --poll --supervise",
            "--status --supervise",
            "--demo --port COM5",
            "--demo --fault-every 0",
            "--profile A --profile B --demo",
            "--stop --demo",
            "--demo --count 0",
            "--port COM1 --profile A --db x --fault-every 2",
            "--status --poll",
        ] {
            assert!(
                parse(args.split_whitespace().map(str::to_string), false).is_err(),
                "{args}"
            );
        }
        for args in ["--demo", "--port COM1", "--port COM1 --profile A --poll"] {
            assert!(
                parse(args.split_whitespace().map(str::to_string), true).is_err(),
                "{args}"
            );
        }
    }
    #[test]
    fn polling_needs_a_bench_build() {
        let args = "--port COM1 --profile A --db test --poll";
        let result = parse(args.split_whitespace().map(str::to_string), false);
        #[cfg(not(feature = "bench-poll"))]
        {
            assert!(result.is_err());
            assert!(!COLLECTOR.contains("--poll"));
        }
        #[cfg(feature = "bench-poll")]
        assert_eq!(result.unwrap().0.mode(), "poll");
    }

    #[test]
    fn port_defaults_to_silent() {
        let (cfg, _) = parse(
            "--port COM1 --db test --profile B"
                .split_whitespace()
                .map(str::to_string),
            false,
        )
        .unwrap();
        assert_eq!(cfg.mode(), "passive");
        assert_eq!(cfg.profile, Source::B);
    }
}
