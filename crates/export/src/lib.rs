//! Portable in-memory encoders. Choosing a destination is the caller's job.
mod font;
mod pdf;
mod xlsx;

#[derive(Clone, Debug)]
pub struct Document {
    pub title: String,
    pub subtitle: String,
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Cell>>,
    pub notes: Vec<String>,
}

impl Document {
    /// Keep summary rows outside the sortable part of the worksheet.
    fn totals_start(&self) -> usize {
        self.rows
            .iter()
            .position(|row| matches!(row.first(),Some(Cell::Text(t)) if t=="Итого"))
            .unwrap_or(self.rows.len())
    }
    fn portrait(&self) -> bool {
        self.columns.len() <= 6
    }
}

#[derive(Clone, Debug)]
pub enum Cell {
    Text(String),
    Number(f64, usize),
    Missing,
}

impl Cell {
    pub fn display(&self) -> String {
        match self {
            Self::Text(s) => s.clone(),
            Self::Number(n, p) => format!("{n:.p$}").replace('.', ","),
            Self::Missing => "—".into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Csv,
    Xlsx,
    Pdf,
}

impl Format {
    pub fn extension(self) -> &'static str {
        match self {
            Self::Csv => "csv",
            Self::Xlsx => "xlsx",
            Self::Pdf => "pdf",
        }
    }
}

pub fn encode(doc: &Document, format: Format) -> Result<Vec<u8>, String> {
    if doc.columns.is_empty() || doc.rows.iter().any(|r| r.len() != doc.columns.len()) {
        return Err("Количество ячеек не совпадает с заголовком отчёта".into());
    }
    if doc
        .rows
        .iter()
        .flatten()
        .any(|c| matches!(c, Cell::Number(n,p) if !n.is_finite() || *p > 15))
    {
        return Err("Некорректное число или точность в отчёте".into());
    }
    match format {
        Format::Csv => Ok(csv(doc)),
        Format::Xlsx => xlsx::encode(doc).map_err(|e| format!("Ошибка XLSX. {e}")),
        Format::Pdf => pdf::encode(doc),
    }
}

// One rectangular table, with missing measurements distinct from measured zero.
fn csv(doc: &Document) -> Vec<u8> {
    fn record(out: &mut String, fields: impl Iterator<Item = String>) {
        for (i, s) in fields.enumerate() {
            if i > 0 {
                out.push(';');
            }
            if s.contains([';', '"', '\r', '\n']) {
                out.push('"');
                out.push_str(&s.replace('"', "\"\""));
                out.push('"');
            } else {
                out.push_str(&s);
            }
        }
        out.push_str("\r\n");
    }
    let mut out = String::from("\u{feff}");
    record(&mut out, doc.columns.iter().cloned());
    for r in &doc.rows {
        record(
            &mut out,
            r.iter().map(|c| match c {
                Cell::Missing => String::new(),
                _ => c.display(),
            }),
        );
    }
    out.into_bytes()
}

#[cfg(test)]
mod tests {
    use super::*;
    fn report() -> Document {
        Document {
            title: "Суточная ведомость Эшкакона".into(),
            subtitle: "Профиль A · 15 июня 2025".into(),
            columns: vec![
                "Фильтр №".into(),
                "Объём, м³".into(),
                "D1, м".into(),
                "D2, м".into(),
            ],
            rows: vec![vec![
                Cell::Text("А; \"Б\"".into()),
                Cell::Number(12.5, 2),
                Cell::Missing,
                Cell::Number(0., 3),
            ]],
            notes: vec!["Начальник смены _____________________".into()],
        }
    }

    #[test]
    fn csv_preserves_utf8_quotes_and_empty_measurements() {
        let bytes = encode(&report(), Format::Csv).unwrap();
        assert_eq!(
            String::from_utf8(bytes).unwrap(),
            "\u{feff}Фильтр №;Объём, м³;D1, м;D2, м\r\n\"А; \"\"Б\"\"\";12,50;;0,000\r\n"
        );
    }
    #[test]
    fn reject_an_incomplete_row_before_writing() {
        let mut d = report();
        d.rows[0].pop();
        for f in [Format::Pdf, Format::Csv, Format::Xlsx] {
            assert!(encode(&d, f).is_err());
        }
    }
    #[test]
    fn multipage_pdf_contains_embedded_font_and_searchable_russian_text() {
        let mut d = report();
        d.rows.resize(100, d.rows[0].clone());
        let pdf = encode(&d, Format::Pdf).unwrap();
        let data = String::from_utf8_lossy(&pdf);
        assert!(data.starts_with("%PDF-"));
        assert!(data.contains("/FontFile2"));
        assert!(data.contains("/ToUnicode"));
        assert!(data.matches("/Type /Page\n").count() >= 3);
    }
}
