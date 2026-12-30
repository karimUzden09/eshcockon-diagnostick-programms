//! Pipe into tools/archive/check_reports.py. TSV carries unrounded numbers, cell
//! precision, missing values (empty fields), and absolute row jump targets.
use eshkakon_model::{
    Archive, CHANNELS, Cell, DAY, Filter, MINUTES,
    ReportKind::{Daily, Filters, Full, Month, Period, WashStats},
    Source::{A, B},
    Statement, statement,
};
use std::io::{self, Write};
use std::path::Path;

fn frames(out: &mut impl Write, data: &Archive) -> io::Result<()> {
    for (t, f) in data.frames.iter().enumerate() {
        write!(out, "Frame\t{t}\t{}", f.seconds)?;
        for flag in [f.online(A), f.online(B), data.turbidity[t]] {
            write!(out, "\t{}", u8::from(flag))?;
        }
        for state in [Filter::Washing, Filter::Standby] {
            write!(out, "\t")?;
            if let Some(i) = f.filters.iter().position(|&s| s == state) {
                write!(out, "{}", i + 1)?;
            }
        }
        write!(out, "\t{}\t{}", f.wash_seconds, f.wash_volume)?;
        for c in CHANNELS {
            write!(out, "\t")?;
            if f.online(c.source()) {
                write!(out, "{}", f.value(c))?;
            }
        }
        for volume in f.volumes {
            write!(out, "\t")?;
            if f.online(B) {
                write!(out, "{volume}")?;
            }
        }
        for source in [A, B] {
            for partial in data.partial[t][source.index()] {
                write!(out, "\t{}", u8::from(partial))?;
            }
            for n in 1..=4 {
                for total in f.total(source, n) {
                    write!(out, "\t{total}")?;
                }
            }
        }
        writeln!(out)?;
    }
    Ok(())
}

fn sheet(out: &mut impl Write, s: Statement) -> io::Result<()> {
    writeln!(
        out,
        "Sheet\t{:?}\t{:?}\t{}\t{}\t{}\t{}\t{}\t{}",
        s.kind,
        s.profile,
        s.range.start,
        s.range.end,
        s.missing,
        s.doc.columns.len(),
        s.doc.rows.len(),
        s.times.len()
    )?;
    for (i, row) in s.doc.rows.iter().enumerate() {
        if let Some(t) = s.times.get(i) {
            write!(out, "{t}")?;
        }
        for cell in row {
            match cell {
                Cell::Text(text) => write!(out, "\tt:{text}")?,
                Cell::Number(n, p) => write!(out, "\t{p}:{n}")?,
                Cell::Missing => write!(out, "\t")?,
            }
        }
        writeln!(out)?;
    }
    Ok(())
}

fn main() -> io::Result<()> {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/demo-30d.sqlite");
    let data = Archive::open(&path).map_err(io::Error::other)?;
    let mut out = io::BufWriter::new(io::stdout().lock());
    frames(&mut out, &data)?;
    for src in [A, B] {
        for t in (0..MINUTES).step_by(DAY) {
            for kind in [Daily, Full] {
                sheet(&mut out, statement(&data, kind, src, t..t + DAY))?;
            }
        }
        sheet(&mut out, statement(&data, Month, src, 0..MINUTES))?;
        // First/last sample, cross-midnight, a wash, complete outages of A/B,
        // and a long interval with partial first and last days.
        let june15 = 14 * DAY;
        for range in [
            0..1,
            DAY - 1..DAY + 1,
            june15 + 600..june15 + 608,
            june15 + 670..june15 + 685,
            june15 + 855..june15 + 870,
            1..MINUTES - 1,
            MINUTES - 1..MINUTES,
        ] {
            sheet(&mut out, statement(&data, Period, src, range))?;
        }
    }
    for t in (0..MINUTES).step_by(DAY) {
        sheet(&mut out, statement(&data, Filters, A, t..t + DAY))?;
    }
    sheet(&mut out, statement(&data, WashStats, A, 0..MINUTES))?;
    out.flush()
}
