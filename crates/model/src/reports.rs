//! Eshkakon (object 2). The chart, printed reports and exports all read the
//! same immutable archive. Dates here refer to the June 2025 demo clock.
use super::{Archive, CHANNELS, Channel, DAY, MINUTES, Source, hhmm};
use Cell::{Missing, Number, Text};
pub use eshkakon_export::{Cell, Document, Format, encode};
use std::ops::Range;

pub const REPORT_ROWS: usize = 12;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReportKind {
    Daily,
    Full,
    Filters,
    Month,
    Period,
    WashStats,
}

impl ReportKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Daily => "Суточная",
            Self::Full => "Полная",
            Self::Filters => "Промывки",
            Self::Month => "Месячная",
            Self::Period => "За период",
            Self::WashStats => "По фильтрам",
        }
    }
    pub fn is_filter(self) -> bool {
        matches!(self, Self::Filters | Self::WashStats)
    }
    pub fn is_day(self) -> bool {
        matches!(self, Self::Daily | Self::Full | Self::Filters)
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ReportAction {
    Kind(ReportKind),
    Profile(Source),
    Sensors(bool),
    Page(usize),
    StartHere,
    EndHere,
    WholeMonth,
    Export(Format),
    Print,
    Folder,
}

#[derive(Debug)]
pub struct Statement {
    pub doc: Document,
    pub kind: ReportKind,
    pub profile: Source,
    pub range: Range<usize>,
    /// Archive position for each data row. Totals have no jump target.
    pub times: Vec<usize>,
    pub missing: usize,
}

impl Statement {
    pub fn pages(&self) -> usize {
        self.times.len().div_ceil(REPORT_ROWS).max(1)
    }
    pub fn filename(&self) -> String {
        let prefix = match self.kind {
            ReportKind::Daily => "hours",
            ReportKind::Full => "minutes",
            ReportKind::Filters => "washes",
            ReportKind::Month => "month",
            ReportKind::Period => "period",
            ReportKind::WashStats => "filters",
        };
        let stamp = |t: usize| format!("{:02}-{:02}{:02}", t / DAY + 1, t % DAY / 60, t % 60);
        let date = if self.kind.is_day() {
            format!("-{:02}", self.range.start / DAY + 1)
        } else if self.kind == ReportKind::Period {
            format!("-{}_{}", stamp(self.range.start), stamp(self.range.end - 1))
        } else {
            String::new()
        };
        format!("demo-2025-06{date}-{:?}-{prefix}", self.profile)
    }
}

pub fn stamp(t: usize) -> String {
    format!("{:02}.06 {}", t / DAY + 1, hhmm(t))
}

/// The counter delta in Unit11 and Datamodul is already integrated in time.
/// An unexplained reset, invalid scale or rollover must not become a positive volume.
pub fn counter_volume(start: f64, end: f64, k1: f64, k2: f64) -> Option<f64> {
    if ![start, end, k1, k2].iter().all(|n| n.is_finite())
        || start < 0.
        || end < start
        || k1 <= 0.
        || k2 <= 0.
    {
        return None;
    }
    let v = (end - start) * k1 / (k2 * 3600.);
    v.is_finite().then_some(v)
}

fn sensors(src: Source) -> Vec<Option<Channel>> {
    // Keep the PRI positions. Do not copy a reading between controllers.
    (1..=if src == Source::A { 9 } else { 8 })
        .map(|i| {
            let code = format!("{src:?}·D{i}");
            CHANNELS.into_iter().find(|c| c.code() == code)
        })
        .collect()
}

fn measurement_row(
    data: &Archive,
    range: Range<usize>,
    label: String,
    src: Source,
    analog: &[Option<Channel>],
    instant: bool,
) -> Vec<Cell> {
    let slots = range.len();
    let mut flows = [0.; 4];
    let mut readings = [0.; 9];
    let mut valid = 0;
    for frame in &data.frames[range] {
        if !frame.online(src) {
            continue;
        }
        valid += 1;
        for (i, q) in flows.iter_mut().enumerate() {
            *q += frame.value(Channel::Flow(src, i as u8 + 1));
        }
        for (i, ch) in analog.iter().enumerate() {
            if let Some(c) = ch {
                readings[i] += frame.value(*c);
            }
        }
    }
    let mut row = vec![Text(label)];
    let meter = |v: f64| {
        if valid == 0 {
            Missing
        } else if instant {
            Number(v, 0)
        }
        // Demo has m³/h, not controller pulses. One valid reading per minute
        // contributes 60 seconds to a normalized counter. No PRI scaling twice.
        else {
            counter_volume(0., v * 60., 1., 1.).map_or(Missing, |n| Number(n, 2))
        }
    };
    row.extend(flows.map(meter));
    row.push(meter(flows[0] + flows[1]));
    row.push(Number((slots - valid) as f64, 0));
    for (i, ch) in analog.iter().enumerate() {
        row.push(match ch {
            Some(c) if valid > 0 => Number(
                readings[i] / valid as f64,
                if instant {
                    c.decimals()
                } else {
                    c.decimals().max(2)
                },
            ),
            _ => Missing,
        });
    }
    row
}

/// Simulate Pascal Single storage in Rp_zur.drS, then OtchetV.SummRash.
/// Datamodul.TzurCalcFields uses the two stored fields to compute Rsum.
fn legacy_sums(rows: &[Vec<Cell>]) -> [Vec<Cell>; 2] {
    let mut out = vec![Missing; rows[0].len()];
    out[0] = Text("DOM2000".into());
    let mut printed = out.clone();
    printed[0] = Text("Печать".into());
    let mut unrounded = [0.; 5];
    let mut sum = [0.; 5];
    let mut seen = false;
    for row in rows {
        if matches!(row[1], Missing) {
            continue;
        }
        seen = true;
        let mut v = [0.; 5];
        for i in 0..4 {
            if let Number(n, _) = row[i + 1] {
                v[i] = n as f32 as f64;
            }
        }
        v[4] = v[0] + v[1];
        for i in 0..5 {
            unrounded[i] += v[i];
            sum[i] = (sum[i] + v[i]).round_ties_even();
        }
    }
    if seen {
        for (i, v) in sum.into_iter().enumerate() {
            out[i + 1] = Number(v, 0);
            // QuickReport SUM with mask 0. Assume positive half units round up.
            printed[i + 1] = Number(unrounded[i].round(), 0);
        }
    }
    [out, printed]
}

fn measurements(data: &Archive, s: &mut Statement) {
    let src = s.profile;
    let analog = sensors(src);
    let doc = &mut s.doc;
    let instant = s.kind == ReportKind::Full;
    let time = match s.kind {
        ReportKind::Daily => "До",
        ReportKind::Full => "Время",
        _ => "Дата",
    };
    let names = if src == Source::A {
        ["№22", "№21", "Пром.", "Ø800"]
    } else {
        ["Ø600", "Ø700", "Пром.", "Летний"]
    };
    doc.columns.push(time.into());
    doc.columns.extend(
        names
            .iter()
            .enumerate()
            .map(|(i, name)| format!("R{} {name}", i + 1)),
    );
    doc.columns.extend(["Всего".into(), "Пропуск, мин".into()]);
    for (i, c) in analog.iter().enumerate() {
        let short = match c {
            Some(Channel::Uglovoy) => "Угол.",
            Some(Channel::Reservoir) => "Отм.",
            Some(Channel::Tank1000) => "1000",
            Some(Channel::Tank300) => "300",
            Some(Channel::AirTemp) => "Возд.",
            Some(Channel::WaterTemp) => "Вода",
            Some(Channel::TurbidityIn) => "Вход",
            Some(Channel::TurbidityOut) => "Выход",
            Some(Channel::Section(n)) => {
                doc.columns.push(format!("D{} Отс.{n}", i + 1));
                continue;
            }
            _ => "",
        };
        doc.columns
            .push(format!("D{} {short}", i + 1).trim().to_owned());
    }
    let mut start = s.range.start;
    while start < s.range.end {
        let (end, label) = match s.kind {
            ReportKind::Daily => (start + 60, format!("{:02}:00", start % DAY / 60 + 1)),
            ReportKind::Full => (start + 1, hhmm(start)),
            _ => (
                ((start / DAY + 1) * DAY).min(s.range.end),
                format!("{:02}.06", start / DAY + 1),
            ),
        };
        s.times.push(start);
        doc.rows.push(measurement_row(
            data,
            start..end,
            label,
            src,
            &analog,
            instant,
        ));
        start = end;
    }
    if !instant {
        let total = measurement_row(data, s.range.clone(), "Итого".into(), src, &analog, false);
        let legacy = (s.kind == ReportKind::Daily).then(|| legacy_sums(&doc.rows));
        doc.rows.push(total);
        if let Some(rows) = legacy {
            doc.rows.extend(rows);
        }
    }
    doc.notes.push(
        if instant {
            "R в м³/ч по минутам. Всего = R1 + R2. Мгновенные расходы не суммируются по времени."
        } else {
            "R в м³ за интервал. Всего = R1 + R2. Для D показаны средние по полученным измерениям."
        }
        .into(),
    );
    doc.notes.push(format!(
        "Пропущено {} из {} мин. Учитываются только полученные минуты.",
        s.missing,
        s.range.len()
    ));
    doc.notes.push(if src==Source::A{"D1–D8 в метрах. В демо нет A·D3 и A·D9. Прочерк или пустое поле означает отсутствие показания."}
        else{"D3 в метрах, D5–D6 в °C, D7–D8 в ЕМФ. В демо нет B·D1, D2 и D4. В профиле B задано восемь датчиков."}.into());
    if s.kind == ReportKind::Daily {
        doc.notes.push(
            "Время конца часа. Округление в DOM2000 на экране после каждого часа, в строке «Печать» один раз за сутки."
                .into(),
        );
    }
}

fn filters(data: &Archive, s: &mut Statement) {
    let doc = &mut s.doc;
    if s.kind == ReportKind::Filters {
        doc.columns = [
            "Фильтр №",
            "Событие",
            "Включение",
            "Отключение",
            "Объём, м³",
            "Интервал",
        ]
        .map(String::from)
        .to_vec();
        for w in &data.washes {
            let filter = Number(w.filter as f64, 0);
            if s.range.contains(&w.start) {
                s.times.push(w.start);
                doc.rows.push(vec![
                    filter.clone(),
                    Text("Промывка".into()),
                    Text(hhmm(w.start)),
                    Missing,
                    Missing,
                    Missing,
                ]);
            }
            if s.range.contains(&w.end) {
                let minutes = w.end - w.start;
                s.times.push(w.end);
                doc.rows.push(vec![
                    filter,
                    Text("Снято".into()),
                    Missing,
                    Text(hhmm(w.end)),
                    Number(w.volume, 6),
                    Text(format!("{:02}:{:02}:00", minutes / 60, minutes % 60)),
                ]);
            }
        }
        doc.notes.push("Начало и конец записаны отдельно. Объём и длительность указаны только при завершении цикла.".into());
    } else {
        doc.columns = [
            "Фильтр №",
            "Промывок",
            "Минут",
            "Объём, м³",
            "Среднее, м³",
            "Макс., м³",
        ]
        .map(String::from)
        .to_vec();
        for n in 1..=13 {
            let cycles: Vec<_> = data
                .washes
                .iter()
                .filter(|w| (w.filter == n || n == 13) && s.range.contains(&w.end))
                .collect();
            let volume = cycles.iter().map(|w| w.volume).sum::<f64>();
            let minutes = cycles.iter().map(|w| w.end - w.start).sum::<usize>();
            let peak = cycles.iter().map(|w| w.volume).reduce(f64::max);
            let label = if n == 13 {
                Text("Итого".into())
            } else {
                s.times
                    .push(cycles.first().map_or(s.range.start, |w| w.start));
                Number(n as f64, 0)
            };
            doc.rows.push(vec![
                label,
                Number(cycles.len() as f64, 0),
                Number(minutes as f64, 0),
                Number(volume, 2),
                if cycles.is_empty() {
                    Missing
                } else {
                    Number(volume / cycles.len() as f64, 2)
                },
                peak.map_or(Missing, |v| Number(v, 2)),
            ]);
        }
        doc.notes.push("Сводка по завершённым циклам за календарный месяц. Среднее и максимум даны на одну промывку.".into());
    }
    doc.notes.push(
        "Объём рассчитан по A·R3 за время промывки. Показания B·R3 учитываются отдельно.".into(),
    );
}

/// The archive contains exactly 30 complete days. Day forms take the day
/// containing the first minute. The period report accepts partial days.
pub fn statement(
    data: &Archive,
    kind: ReportKind,
    profile: Source,
    requested: Range<usize>,
) -> Statement {
    let first = requested.start.min(MINUTES - 1);
    let day = first / DAY;
    let range = match kind {
        ReportKind::Period => first..requested.end.clamp(first + 1, MINUTES),
        ReportKind::Month | ReportKind::WashStats => 0..MINUTES,
        _ => day * DAY..(day + 1) * DAY,
    };
    let profile = if kind.is_filter() { Source::A } else { profile };
    let missing = data.frames[range.clone()]
        .iter()
        .filter(|f| !f.online(profile))
        .count();
    let date = if kind.is_day() {
        format!("{:02} июня 2025", day + 1)
    } else if kind == ReportKind::Period {
        format!("{} – {} · 2025", stamp(range.start), stamp(range.end - 1))
    } else {
        "Июнь 2025".into()
    };
    let title = match kind {
        ReportKind::Daily => "Суточная ведомость работы сооружений водоснабжения города",
        ReportKind::Full => "Суточная ведомость по опросам",
        ReportKind::Month => "Месячная ведомость",
        ReportKind::Period => "Расход воды за период",
        ReportKind::Filters => "Суточная ведомость фильтров",
        ReportKind::WashStats => "Промывки по фильтрам за месяц",
    };
    let units = if kind.is_filter() {
        "A·R3"
    } else if kind == ReportKind::Full {
        "м³/ч"
    } else {
        "м³"
    };
    let mut s = Statement {
        kind,
        range,
        profile,
        missing,
        times: Vec::new(),
        doc: Document {
            title: title.into(),
            subtitle: format!(
                "Эшкакон   /   Профиль {profile:?}   /   {date}   /   {units}   /   ДЕМО"
            ),
            columns: vec![],
            rows: vec![],
            notes: vec![],
        },
    };
    if kind.is_filter() {
        filters(data, &mut s);
    } else {
        measurements(data, &mut s);
    }
    s.doc
        .notes
        .push("Начальник смены ________________________".into());
    s
}

/// Shared by every UI. Day forms follow the archive date. Period endpoints
/// are both inclusive in the picker and converted once to half-open bounds.
pub struct Reports {
    pub sheet: Statement,
    pub page: usize,
    pub sensors: bool,
    pub profile: Source,
    pub period: Range<usize>,
}
impl Reports {
    pub fn new(data: &Archive, cursor: usize) -> Self {
        Self {
            sheet: statement(data, ReportKind::Daily, Source::A, cursor..cursor + 1),
            page: 0,
            sensors: false,
            profile: Source::A,
            period: 0..MINUTES,
        }
    }
    pub fn update(&mut self, data: &Archive, cursor: usize, intent: Option<ReportAction>) {
        use ReportAction::*;
        let mut kind = self.sheet.kind;
        match intent {
            Some(Export(_) | Print | Folder) => return,
            Some(Kind(k)) => {
                kind = k;
                self.sensors = false;
            }
            Some(Profile(s)) if !kind.is_filter() => self.profile = s,
            Some(Sensors(active)) if !kind.is_filter() => self.sensors = active,
            Some(Page(n)) => {
                self.page = n.min(self.sheet.pages() - 1);
                return;
            }
            Some(StartHere) => self.period = cursor..self.period.end.max(cursor + 1),
            Some(EndHere) => self.period = self.period.start.min(cursor)..cursor + 1,
            Some(WholeMonth) => self.period = 0..MINUTES,
            _ => {}
        }
        let range = match kind {
            ReportKind::Period => self.period.clone(),
            ReportKind::Month | ReportKind::WashStats => 0..MINUTES,
            _ => {
                let start = cursor / DAY * DAY;
                start..start + DAY
            }
        };
        let src = if kind.is_filter() {
            Source::A
        } else {
            self.profile
        };
        if self.sheet.range != range || self.sheet.kind != kind || src != self.sheet.profile {
            self.sheet = statement(data, kind, src, range);
            self.page = 0;
        }
        if kind == ReportKind::Full && !matches!(intent, Some(Sensors(_))) {
            self.page = cursor % DAY / REPORT_ROWS;
        }
    }
}
