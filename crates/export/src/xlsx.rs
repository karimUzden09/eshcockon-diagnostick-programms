use super::{Cell, Document};
use rust_xlsxwriter::{Format, FormatAlign, Workbook, XlsxError};

pub fn encode(doc: &Document) -> Result<Vec<u8>, XlsxError> {
    let mut book = Workbook::new();
    let sheet = book.add_worksheet();
    let last = (doc.columns.len() - 1) as u16;
    let end = doc.rows.len() as u32 + 3;
    if !doc.portrait() {
        sheet.set_landscape();
    }
    sheet
        .set_name("Ведомость")?
        .set_paper_size(9)
        .set_print_fit_to_pages(1, 0)
        .set_footer("&LЭшкакон&RСтраница &P из &N")
        .set_freeze_panes(4, 1)?
        .set_repeat_rows(0, 3)?;
    let base = Format::new()
        .set_font_size(11)
        .set_font_color(0x173447)
        .set_align(FormatAlign::VerticalCenter);
    let title = base.clone().set_font_size(15).set_bold().set_text_wrap();
    let note = base.clone().set_font_color(0x365565).set_text_wrap();
    let head = base
        .clone()
        .set_background_color(0x145568)
        .set_font_color(0xFFFFFF)
        .set_bold()
        .set_text_wrap()
        .set_align(FormatAlign::Center);
    let mut banner = |row: u32, text: &str, style: &Format, height: f64| -> Result<(), XlsxError> {
        sheet.set_row_height(row, height)?;
        if last == 0 {
            sheet.write_string_with_format(row, 0, text, style)?;
        } else {
            sheet.merge_range(row, 0, row, last, text, style)?;
        }
        Ok(())
    };
    banner(0, &doc.title, &title, 28.)?;
    banner(1, &doc.subtitle, &note, 30.)?;
    for (i, s) in doc.notes.iter().enumerate() {
        banner(end + 2 + i as u32, s, &note, 30.)?;
    }
    sheet.set_row_height(3, 36.)?;
    for (i, column) in doc.columns.iter().enumerate() {
        let w = doc
            .rows
            .iter()
            .map(|r| r[i].display().chars().count())
            .max()
            .unwrap_or(0);
        let min = 96_usize.div_ceil(doc.columns.len()).max(12);
        let width = (w + 3)
            .max(column.chars().count().min(20) + 3)
            .clamp(min, 100);
        sheet.set_column_width(i as u16, width as f64)?;
        sheet.write_string_with_format(3, i as u16, column, &head)?;
    }
    let totals = doc.totals_start();
    if totals > 0 {
        sheet.autofilter(3, 0, totals as u32 + 3, last)?;
    }
    let stripe = base.clone().set_background_color(0xEDF5F8);
    let total = base.clone().set_bold().set_background_color(0xD1F0EB);
    let comparison = base.clone().set_background_color(0xFAF0DB);
    let formats = [base, stripe, total, comparison].map(|text| {
        let numbers: Vec<_> = (0..=15)
            .map(|p| {
                let pattern = if p == 0 {
                    "0".to_owned()
                } else {
                    format!("0.{}", "0".repeat(p))
                };
                text.clone().set_num_format(pattern)
            })
            .collect();
        (text.set_text_wrap(), numbers)
    });
    for (i, cells) in doc.rows.iter().enumerate() {
        let row = i as u32 + 4;
        let style = if i < totals {
            i % 2
        } else if i == totals {
            2
        } else {
            3
        };
        let (text, numbers) = &formats[style];
        for (j, cell) in cells.iter().enumerate() {
            let col = j as u16;
            match cell {
                Cell::Number(n, p) => sheet.write_number_with_format(row, col, *n, &numbers[*p])?,
                Cell::Text(s) => sheet.write_string_with_format(row, col, s, text)?,
                Cell::Missing => sheet.write_blank(row, col, text)?,
            };
        }
    }
    book.save_to_buffer()
}
