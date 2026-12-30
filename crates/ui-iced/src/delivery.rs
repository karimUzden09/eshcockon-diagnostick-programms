//! File and desktop operations for explicit report actions only.
use eshkakon_model::{Document, Format, ReportAction, Statement, encode};
use std::{
    env,
    fs::{self, File},
    io::{self, ErrorKind, Write},
    path::{self, Path},
    process::Command,
};

pub fn deliver(sheet: &Statement, action: ReportAction) -> Result<String, String> {
    deliver_doc(&sheet.doc, &sheet.filename(), action)
}

pub fn deliver_doc(doc: &Document, filename: &str, action: ReportAction) -> Result<String, String> {
    let (dir, label) = if let Some(value) = env::var_os("ESHKAKON_REPORT_DIR") {
        if value.is_empty() {
            return Err("Не задан путь в ESHKAKON_REPORT_DIR".into());
        }
        let dir = path::absolute(value).map_err(|_| "Проверьте путь в ESHKAKON_REPORT_DIR")?;
        let label = dir.display().to_string();
        (dir, label)
    } else {
        let home = env::home_dir()
            .filter(|p| p.is_absolute() && p.is_dir())
            .ok_or("Не удалось определить домашнюю папку")?;
        let downloads = home.join("Downloads");
        if downloads.is_dir() {
            (downloads.join("Эшкакон"), "Загрузки/Эшкакон".into())
        } else {
            (home.join("Эшкакон"), "~/Эшкакон".into())
        }
    };
    deliver_to(doc, filename, action, &dir, &label, open)
}

fn deliver_to(
    doc: &Document,
    filename: &str,
    action: ReportAction,
    dir: &Path,
    label: &str,
    launch: impl FnOnce(&Path) -> io::Result<()>,
) -> Result<String, String> {
    use ReportAction::{Export, Folder, Print};
    let format = match action {
        Export(format) => Some(format),
        Print => Some(Format::Pdf),
        Folder => None,
        _ => return Err("Неизвестное действие с ведомостью".into()),
    };
    fs::create_dir_all(dir).map_err(|_| "Не удалось создать папку ведомостей")?;
    let Some(format) = format else {
        launch(dir).map_err(|_| "Не удалось открыть папку ведомостей")?;
        return Ok("Открытие папки ведомостей".into());
    };

    let bytes = encode(doc, format).map_err(|e| {
        if e.chars().count() > 73 {
            format!("{}…", e.chars().take(72).collect::<String>())
        } else {
            e
        }
    })?;
    let name =
        write_new(dir, filename, format.extension(), &bytes).map_err(|e| match e.kind() {
            ErrorKind::PermissionDenied => "Нет прав для записи в папку ведомостей",
            ErrorKind::StorageFull => "Недостаточно места для сохранения ведомости",
            _ => "Не удалось записать файл ведомости",
        })?;
    if action == Print {
        launch(&dir.join(&name)).map_err(|_| "PDF сохранён. Не удалось открыть просмотрщик")?;
        return Ok("PDF сохранён. Для печати выберите «Печать» в просмотрщике".into());
    }
    let message = format!("Сохранено в {label} · {name}");
    Ok(if message.chars().count() <= 73 {
        message
    } else {
        format!("Сохранено · {name}")
    })
}

fn write_new(dir: &Path, stem: &str, extension: &str, bytes: &[u8]) -> io::Result<String> {
    let mut name = format!("{stem}.{extension}");
    let mut n = 1;
    loop {
        let path = dir.join(&name);
        match File::create_new(&path) {
            Ok(mut file) => {
                if let Err(e) = file.write_all(bytes).and_then(|_| file.sync_all()) {
                    drop(file);
                    let _ = fs::remove_file(path);
                    return Err(e);
                }
                return Ok(name);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => {
                n += 1;
                name = format!("{stem} ({n}).{extension}");
            }
            Err(e) => return Err(e),
        }
    }
}

// Paths are absolute and passed as a single argument, without shell expansion.
fn open(path: &Path) -> io::Result<()> {
    #[cfg(target_os = "windows")]
    let viewer = "explorer.exe";
    #[cfg(target_os = "macos")]
    let viewer = "/usr/bin/open";
    #[cfg(not(any(target_os = "windows", target_os = "macos")))]
    let viewer = "xdg-open";
    let mut child = Command::new(viewer).arg(path).spawn()?;
    // Some desktop launchers live until the document closes.
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use eshkakon_model::{Cell, ReportKind, Source};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn sheet() -> Statement {
        Statement {
            doc: Document {
                title: "Тест".into(),
                subtitle: "Демо".into(),
                columns: vec!["Час".into(), "Объём".into()],
                rows: vec![vec![Cell::Text("01:00".into()), Cell::Number(12., 2)]],
                notes: vec![],
            },
            kind: ReportKind::Daily,
            profile: Source::A,
            range: 0..1440,
            times: vec![0],
            missing: 0,
        }
    }

    fn temporary() -> std::path::PathBuf {
        use std::sync::atomic::{AtomicUsize, Ordering};
        static SERIAL: AtomicUsize = AtomicUsize::new(0);
        let nonce = SERIAL.fetch_add(1, Ordering::Relaxed);
        let id = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = env::temp_dir().join(format!("eshkakon-{}-{id}-{nonce}", std::process::id()));
        fs::create_dir(&base).unwrap();
        base
    }

    #[test]
    fn exports_leave_the_original_untouched_and_never_launch_a_viewer() {
        let base = temporary();
        let dir = base.join("Отчёты за июнь");
        let report = sheet();
        let export = |format| {
            deliver_to(
                &report.doc,
                &report.filename(),
                ReportAction::Export(format),
                &dir,
                "Эшкакон",
                |_| panic!(),
            )
            .unwrap()
        };
        for format in [Format::Csv, Format::Xlsx, Format::Pdf] {
            let file = format!("{}.{}", report.filename(), format.extension());
            assert!(export(format).ends_with(&file));
            let bytes = fs::read(dir.join(file)).unwrap();
            let header: &[u8] = match format {
                Format::Csv => b"\xef\xbb\xbf",
                Format::Xlsx => b"PK",
                Format::Pdf => b"%PDF-",
            };
            assert!(bytes.starts_with(header));
        }
        let csv = dir.join(format!("{}.csv", report.filename()));
        fs::write(&csv, b"preserve").unwrap();
        assert!(export(Format::Csv).ends_with(" (2).csv"));
        assert!(export(Format::Csv).ends_with(" (3).csv"));
        assert_eq!(fs::read(csv).unwrap(), b"preserve");
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn folder_and_print_launch_only_the_requested_directory_or_new_pdf() {
        let base = temporary();
        let dir = base.join("Эшкакон");
        let report = sheet();
        let mut launched = vec![];
        for action in [
            ReportAction::Folder,
            ReportAction::Print,
            ReportAction::Print,
        ] {
            deliver_to(
                &report.doc,
                &report.filename(),
                action,
                &dir,
                "Эшкакон",
                |path| {
                    assert!(path.exists());
                    launched.push(path.to_owned());
                    Ok(())
                },
            )
            .unwrap();
        }
        let expected = [
            dir.clone(),
            dir.join(format!("{}.pdf", report.filename())),
            dir.join(format!("{} (2).pdf", report.filename())),
        ];
        assert_eq!(launched, expected);
        assert!(fs::read(&launched[2]).unwrap().starts_with(b"%PDF-"));
        fs::remove_dir_all(base).unwrap();
    }

    #[test]
    fn failed_viewer_keeps_the_pdf_but_invalid_data_never_launches() {
        let dir = temporary();
        let mut report = sheet();
        let error = deliver_to(
            &report.doc,
            &report.filename(),
            ReportAction::Print,
            &dir,
            "Эшкакон",
            |_| Err(ErrorKind::NotFound.into()),
        )
        .unwrap_err();
        assert!(error.contains("PDF сохранён"));
        assert!(dir.join(format!("{}.pdf", report.filename())).is_file());
        report.doc.columns.clear();
        assert!(
            deliver_to(
                &report.doc,
                &report.filename(),
                ReportAction::Print,
                &dir,
                "Эшкакон",
                |_| panic!()
            )
            .is_err()
        );
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
}
