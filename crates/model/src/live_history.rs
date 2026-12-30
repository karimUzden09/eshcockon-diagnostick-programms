//! Live archive browsing never uses the fixed June playback clock.
use super::{Cell, Channel, Document, Source};
pub use eshkakon_archive::live_history::{Day, ROWS};
use eshkakon_archive::live_history::{Key, read};
use std::path::Path;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Action {
    Select(Source),
    Channel(Channel),
    PreviousDay,
    NextDay,
    Latest,
    Older,
    Newer,
}

#[derive(Debug)]
pub struct Sheet {
    pub doc: Document,
    pub filename: String,
}

pub fn mode_label(mode: &str) -> &'static str {
    match mode {
        "demo" => "Эмулятор",
        "poll" => "Стенд",
        "passive" => "Приём",
        _ => "Неизвестный режим",
    }
}

fn report(day: &Day, source: Source) -> Sheet {
    let rows = day
        .summaries
        .iter()
        .map(|summary| {
            let c = summary.channel;
            let mut row = vec![
                Cell::Text(day.iso.clone()),
                Cell::Text(format!("{}  {}", c.code(), c.name())),
                Cell::Text(c.unit().into()),
                Cell::Number(summary.count as f64, 0),
            ];
            // The same precision keeps the displayed mean within its bounds.
            let places = c.decimals().max(2);
            for v in summary.stats {
                row.push(v.map_or(Cell::Missing, |value| Cell::Number(value, places)));
            }
            row
        })
        .collect();
    let mode = mode_label(&day.mode);
    Sheet {
        filename: format!("eles-{}-{}-{source:?}-summary", day.mode, day.iso),
        doc: Document {
            title: format!("Эшкакон. Сводка за сутки · {mode}"),
            subtitle: format!(
                "{} UTC · Профиль {source:?} · Блоков показаний {}",
                day.iso, day.total
            ),
            columns: [
                "Дата UTC",
                "Канал",
                "Ед.",
                "Замеров",
                "Минимум",
                "Среднее",
                "Максимум",
            ]
            .map(str::to_string)
            .to_vec(),
            rows,
            notes: vec![
                "Среднее арифметическое доступных замеров. Пропуски исключены.".into(),
                "Время приёма на ПК. Калибровка и единицы датчиков требуют сверки.".into(),
            ],
        },
    }
}

#[derive(Debug)]
pub struct History {
    pub channel: Channel,
    pub day: Option<Day>,
    pub error: Option<String>,
    pinned: Option<i64>,
    pages: Vec<Key>,
    sheet: Option<Sheet>,
}

impl Default for History {
    fn default() -> Self {
        Self {
            channel: Channel::Flow(Source::A, 1),
            day: None,
            error: None,
            pinned: None,
            pages: Vec::new(),
            sheet: None,
        }
    }
}

impl History {
    pub fn sheet(&self) -> Option<&Sheet> {
        self.sheet.as_ref()
    }

    pub fn page(&self) -> usize {
        self.pages.len() + 1
    }

    pub fn update(&mut self, path: &Path, action: Option<Action>) {
        use Action::*;
        match action {
            Some(Select(src)) => {
                self.channel = super::Channel::Flow(src, 1);
                self.pinned = None;
                self.pages.clear();
            }
            Some(Channel(c)) if super::CHANNELS.contains(&c) => {
                if c.source() != self.channel.source() {
                    self.pinned = None;
                    self.pages.clear();
                }
                self.channel = c;
            }
            Some(PreviousDay | NextDay) => {
                let t = self.day.as_ref().and_then(|d| {
                    if action == Some(PreviousDay) {
                        d.previous
                    } else {
                        d.next
                    }
                });
                if let Some(t) = t {
                    self.pinned = Some(t);
                    self.pages.clear();
                }
            }
            Some(Latest) => {
                self.pinned = None;
                self.pages.clear();
            }
            Some(Older) => {
                if let Some(d) = &self.day
                    && let Some(anchor) = d.older
                {
                    self.pinned = Some(d.start);
                    self.pages.push(anchor);
                }
            }
            Some(Newer) => {
                self.pages.pop();
            }
            Some(Channel(_)) | None => {}
        }
        let result = read(path, self.channel, self.pinned, self.pages.last().copied());
        self.error = result.as_ref().err().cloned();
        self.day = result.ok().flatten();
        self.sheet = self
            .day
            .as_ref()
            .filter(|d| d.total > 0)
            .map(|d| report(d, self.channel.source()));
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Format, encode};

    #[test]
    fn report_and_pages_use_only_collector_rows_and_clear_on_failure() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/eles-example.sqlite");
        let mut view = History::default();
        view.update(&path, None);
        let first = view.day.as_ref().unwrap();
        assert_eq!(first.mode, "demo");
        let anchor = first.older.unwrap();
        view.update(&path, Some(Action::Older));
        assert_eq!(view.page(), 2);
        assert_eq!(view.day.as_ref().unwrap().rows[0].key, anchor);
        view.update(&path, Some(Action::Newer));
        assert_eq!(view.page(), 1);
        view.update(&path, Some(Action::Select(Source::B)));
        view.update(&path, Some(Action::Channel(Channel::Chlorine)));
        let b = view.day.as_ref().unwrap();
        assert!(b.rows.iter().all(|r| r.value.is_none()));
        let sheet = view.sheet().unwrap();
        assert!(sheet.filename.starts_with("eles-demo-"));
        assert!(sheet.filename.ends_with("-B-summary"));
        assert!(
            sheet
                .doc
                .rows
                .iter()
                .all(|row| row[1].display().starts_with("B·"))
        );
        for format in [Format::Pdf, Format::Csv, Format::Xlsx] {
            let bytes = encode(&sheet.doc, format).unwrap();
            assert!(!bytes.is_empty());
        }
        view.update(&path.with_file_name("demo-30d.sqlite"), None);
        assert!(view.error.is_some() && view.sheet().is_none() && view.day.is_none());
    }
}
