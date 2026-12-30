//! Generate a complete set of June 2025 demo reports in a new directory.
use eshkakon_model::{Archive, DAY, Format, MINUTES, ReportKind, Source, encode, statement};
use std::{
    env,
    error::Error,
    fs::{self, File},
    io::Write,
    path::{Path, PathBuf},
};

fn main() -> Result<(), Box<dyn Error>> {
    let mut args = env::args_os().skip(1);
    let (Some(output), None) = (args.next(), args.next()) else {
        return Err(
            "Укажите новую папку. cargo run -p eshkakon-model --example statements -- <папка>"
                .into(),
        );
    };
    let output = PathBuf::from(output);
    let db = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../data/demo-30d.sqlite");
    let archive = Archive::open(&db)?;
    fs::create_dir(&output)
        .map_err(|e| format!("Не удалось создать новую папку {}. {e}", output.display()))?;

    let june15 = 14 * DAY;
    let period_start = june15 + 11 * 60 + 10;
    let mut count = 0;
    for (kind, range) in [
        (ReportKind::Daily, june15..june15 + DAY),
        (ReportKind::Full, june15..june15 + DAY),
        (ReportKind::Filters, june15..june15 + DAY),
        (ReportKind::Month, 0..MINUTES),
        (ReportKind::Period, period_start..period_start + DAY),
        (ReportKind::WashStats, 0..MINUTES),
    ] {
        for src in [Source::A, Source::B] {
            if kind.is_filter() && src == Source::B {
                continue;
            }
            let report = statement(&archive, kind, src, range.clone());
            for format in [Format::Csv, Format::Xlsx, Format::Pdf] {
                let path = output
                    .join(report.filename())
                    .with_extension(format.extension());
                let bytes = encode(&report.doc, format)?;
                File::create_new(&path)
                    .and_then(|mut file| file.write_all(&bytes))
                    .map_err(|e| format!("Не удалось сохранить {}. {e}", path.display()))?;
                count += 1;
            }
        }
    }
    println!("Создано {count} файлов в {}", output.display());
    Ok(())
}
