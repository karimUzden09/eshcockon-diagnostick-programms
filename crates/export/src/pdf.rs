use super::{
    Cell, Document,
    font::{self, Font},
};
use pdf_writer::{Content, Filter, Finish, Name, Pdf, Rect, Ref, TextStr};

// A4 in points with 10 mm margins.
const LEFT: f32 = 29.;
const FOOT: f32 = 48.;

fn wrap(font: &Font, s: &str, size: f32, width: f32) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in s.split('\n') {
        let mut line = String::new();
        let mut used = 0.;
        let space = font.measure(" ", size);
        for word in paragraph.split_whitespace() {
            if !line.is_empty() {
                if used + space + font.measure(word, size) > width {
                    lines.push(std::mem::take(&mut line));
                    used = 0.;
                } else {
                    line.push(' ');
                    used += space;
                }
            }
            for ch in word.chars() {
                let w = font.measure(ch.encode_utf8(&mut [0; 4]), size);
                if used + w > width && !line.is_empty() {
                    lines.push(std::mem::take(&mut line));
                    used = 0.;
                }
                line.push(ch);
                used += w;
            }
        }
        lines.push(line);
    }
    lines
}

struct Row {
    cells: Vec<Vec<String>>,
    height: f32,
}

struct Table {
    widths: Vec<f32>,
    numeric: Vec<bool>,
    size: f32,
    pad: f32,
}

impl Table {
    fn layout(doc: &Document, font: &Font, width: f32) -> Self {
        let size = match doc.columns.len() {
            0..=8 => 10.,
            9..=12 => 9.,
            _ => 8.,
        };
        let pad = if doc.columns.len() <= 8 { 8. } else { 3. };
        let mut widths: Vec<_> = doc
            .columns
            .iter()
            .map(|s| font.measure(s, size).clamp(29., 56.))
            .collect();
        let mut numeric = vec![true; doc.columns.len()];
        numeric[0] = false; // The first column identifies each reading or filter.
        for row in &doc.rows {
            for (i, (w, cell)) in widths.iter_mut().zip(row).enumerate() {
                *w = w.max(font.measure(&cell.display(), size).min(180.));
                if matches!(cell, Cell::Text(_)) {
                    numeric[i] = false;
                }
            }
        }
        let total: f32 = widths.iter().sum();
        let factor = (width - 2. * pad * widths.len() as f32) / total;
        for w in &mut widths {
            *w = *w * factor + 2. * pad;
        }
        Self {
            widths,
            size,
            numeric,
            pad,
        }
    }
    fn row(&self, font: &Font, fields: impl Iterator<Item = String>, header: bool) -> Row {
        let cells: Vec<_> = fields
            .zip(&self.widths)
            .enumerate()
            .map(|(i, (s, w))| {
                if !header && self.numeric[i] {
                    vec![s]
                } else {
                    wrap(font, &s, self.size, w - 2. * self.pad)
                }
            })
            .collect();
        let lines = cells.iter().map(Vec::len).max().unwrap_or(1);
        Row {
            cells,
            height: 6. + (self.size + 2.) * lines as f32,
        }
    }
    fn draw(&self, font: &mut Font, c: &mut Content, y: f32, row: &Row) -> Result<(), String> {
        let mut x = LEFT;
        for (i, (lines, w)) in row.cells.iter().zip(&self.widths).enumerate() {
            let right = self.numeric[i];
            let gaps = (lines.len() - 1) as f32 * (self.size + 2.);
            let mut baseline = y - (row.height + 0.72 * self.size - gaps) / 2.;
            for line in lines {
                // Keep all digits of a wide numeric value on the same line.
                let width = font.measure(line, self.size);
                let scale = ((w - 2. * self.pad) / width).min(1.);
                let offset = if right {
                    w - self.pad - width * scale
                } else {
                    self.pad
                };
                font.draw(c, line, x + offset, baseline, self.size * scale)?;
                baseline -= self.size + 2.;
            }
            x += w;
        }
        Ok(())
    }
}

pub fn encode(doc: &Document) -> Result<Vec<u8>, String> {
    if doc.columns.len() > 32 {
        return Err("Слишком много столбцов для печати на листе А4".into());
    }
    let mut font = Font::new()?;
    let (page_width, page_height) = if doc.portrait() {
        (595., 842.)
    } else {
        (842., 595.)
    };
    let width = page_width - 2. * LEFT;
    let totals = doc.totals_start();
    let table = Table::layout(doc, &font, width);
    let title = wrap(&font, &doc.title, 16., width);
    let subtitle = wrap(&font, &doc.subtitle, 10., width);
    let notes: Vec<_> = doc
        .notes
        .iter()
        .flat_map(|s| wrap(&font, s, 9., width))
        .collect();
    let head = table.row(&font, doc.columns.iter().cloned(), true);
    let mut rows: Vec<_> = doc
        .rows
        .iter()
        .map(|r| table.row(&font, r.iter().map(Cell::display), false))
        .collect();
    let top = page_height - 28. - title.len() as f32 * 21. - subtitle.len() as f32 * 14. - 9.;
    let available = top - head.height - FOOT;
    let note_height = if notes.is_empty() {
        0.
    } else {
        10. + notes.len() as f32 * 14.
    };
    if note_height > available {
        return Err("Заголовок и примечания не помещаются на листе А4".into());
    }
    // Fit daily and monthly summaries on one sheet by tightening the vertical
    // padding only. The type size never changes from one page to the next.
    let required = rows.iter().map(|r| r.height).sum::<f32>() + note_height;
    if required > available && !rows.is_empty() {
        let tight = (required - available + 0.1) / rows.len() as f32;
        if tight <= 4. {
            for row in &mut rows {
                row.height -= tight;
            }
        }
    }
    let mut pages = Vec::new();
    let mut first = 0;
    let mut free = available;
    for (i, row) in rows.iter().enumerate() {
        // Keep the signature and any notes together with at least the last reading.
        let need = row.height + if i + 1 == rows.len() { note_height } else { 0. };
        if need > available {
            return Err("Строка или примечания не помещаются на листе А4".into());
        }
        if need > free {
            pages.push(first..i);
            first = i;
            free = available;
        }
        free -= row.height;
    }
    pages.push(first..rows.len());
    let mut pdf = Pdf::new();
    let tree = Ref::new(2);
    pdf.catalog(Ref::new(1)).pages(tree);
    pdf.document_info(Ref::new(8))
        .title(TextStr(&doc.title))
        .creator(TextStr("Эшкакон"))
        .pair(
            Name(b"UbuntuFontLicence"),
            TextStr(include_str!("../Ubuntu-Font-Licence.txt")),
        );
    let ids = (0..pages.len()).map(|i| Ref::new(10 + 2 * i as i32));
    pdf.pages(tree).kids(ids.clone()).count(pages.len() as i32);
    for (i, (id, range)) in ids.zip(&pages).enumerate() {
        let stream = Ref::new(11 + 2 * i as i32);
        let mut page = pdf.page(id);
        page.media_box(Rect::new(0., 0., page_width, page_height))
            .parent(tree)
            .contents(stream);
        page.resources().fonts().pair(font::RESOURCE, font::FONT);
        page.finish();
        let mut c = Content::new();
        c.set_fill_rgb(0.05, 0.2, 0.27);
        let mut y = page_height - 28.;
        for line in &title {
            font.draw(&mut c, line, LEFT, y - 16., 16.)?;
            y -= 21.;
        }
        for line in &subtitle {
            font.draw(&mut c, line, LEFT, y - 10., 10.)?;
            y -= 14.;
        }
        c.set_fill_rgb(0.07, 0.32, 0.38)
            .rect(LEFT, top - head.height, width, head.height)
            .fill_nonzero()
            .set_fill_rgb(1., 1., 1.);
        table.draw(&mut font, &mut c, top, &head)?;
        y = top - head.height;
        for r in range.clone() {
            let row = &rows[r];
            if r >= totals {
                if r == totals {
                    c.set_fill_rgb(0.82, 0.94, 0.92);
                } else {
                    c.set_fill_rgb(0.98, 0.94, 0.86);
                }
                c.rect(LEFT, y - row.height, width, row.height)
                    .fill_nonzero();
            } else if r % 2 == 1 {
                c.set_fill_rgb(0.92, 0.95, 0.96)
                    .rect(LEFT, y - row.height, width, row.height)
                    .fill_nonzero();
            }
            c.set_fill_rgb(0.05, 0.12, 0.17);
            table.draw(&mut font, &mut c, y, row)?;
            y -= row.height;
        }
        c.set_fill_rgb(0.62, 0.72, 0.75)
            .rect(LEFT, y, width, 0.55)
            .fill_nonzero();
        c.set_fill_rgb(0.14, 0.28, 0.34);
        if i + 1 == pages.len() {
            y -= 10.;
            for s in &notes {
                font.draw(&mut c, s, LEFT, y - 9., 9.)?;
                y -= 14.;
            }
        }
        c.rect(LEFT, 40., width, 0.5).fill_nonzero();
        let label = format!("Страница {} из {}", i + 1, pages.len());
        font.draw(&mut c, "Эшкакон", LEFT, 27., 8.5)?;
        font.draw(
            &mut c,
            &label,
            page_width - LEFT - font.measure(&label, 8.5),
            27.,
            8.5,
        )?;
        pdf.stream(stream, &font::deflate(&c.finish())?)
            .filter(Filter::FlateDecode);
    }
    font.embed(&mut pdf)?;
    Ok(pdf.finish())
}
