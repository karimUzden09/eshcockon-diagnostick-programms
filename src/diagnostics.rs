//! Report failures even before Iced has a window. The panic hook also runs
//! with panic=abort, so close the file before displaying any modal dialog.
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

fn append(dir: &Path, message: &str) -> io::Result<PathBuf> {
    std::fs::create_dir_all(dir)?;
    let path = dir.join("errors.log");
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)?;
    let at = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs();
    writeln!(file, "[unix={at} pid={}] {message}", std::process::id())?;
    file.flush()?;
    Ok(path)
}

pub fn report(message: &str) {
    let result = super::data_dir().and_then(|dir| append(&dir, message).map_err(|e| e.to_string()));
    let text = match result {
        Ok(path) => format!("{message}\n\nЖурнал ошибок\n{}", path.display()),
        Err(e) => format!("{message}\n\nНе удалось записать журнал ошибок. {e}"),
    };
    let _ = writeln!(io::stderr(), "{text}");
    #[cfg(windows)]
    show_dialog(&text);
}

pub fn install_panic_hook() {
    let previous = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        report(&format!("Непредвиденная ошибка Эшкакона.\n{info}"));
        previous(info);
    }));
}

#[cfg(windows)]
fn show_dialog(text: &str) {
    // User32 is already part of Windows, including x86. No event loop needed.
    #[link(name = "user32")]
    unsafe extern "system" {
        fn MessageBoxW(
            owner: *mut std::ffi::c_void,
            text: *const u16,
            title: *const u16,
            flags: u32,
        ) -> i32;
    }
    const MB_ICONERROR: u32 = 0x10;
    let encoded = |s: &str| {
        s.replace('\0', "�")
            .encode_utf16()
            .chain([0])
            .collect::<Vec<_>>()
    };
    let title = encoded("Эшкакон");
    let message = encoded(text);
    // SAFETY: null owner is valid, both NUL-terminated UTF-16 buffers live
    // through this synchronous call, and the OK button is the default.
    unsafe {
        MessageBoxW(
            std::ptr::null_mut(),
            message.as_ptr(),
            title.as_ptr(),
            MB_ICONERROR,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn creates_and_appends_utf8_without_overwriting_earlier_errors() {
        let dir = std::env::temp_dir().join(format!(
            "eshkakon-log-{}-{}",
            std::process::id(),
            SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let file = append(&dir, "ошибка запуска").unwrap();
        let before = std::fs::read_to_string(&file).unwrap();
        assert!(before.contains("ошибка запуска"));
        assert_eq!(append(&dir, "ошибка отрисовки").unwrap(), file);
        let after = std::fs::read_to_string(&file).unwrap();
        assert!(after.starts_with(&before));
        assert!(after.ends_with("ошибка отрисовки\n"));
        assert!(append(&file, "не каталог").is_err());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
