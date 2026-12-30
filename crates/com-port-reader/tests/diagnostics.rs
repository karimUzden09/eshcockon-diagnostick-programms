//! Exercise the shipped CLI. These tests never open a port.
use serial_diagnostics::{Origin, analyze, load};
use std::process::Command;

fn reader() -> Command {
    Command::new(env!("CARGO_BIN_EXE_com_port_reader"))
}

#[test]
fn emulator_to_zip_and_back_with_one_bad_reply() {
    let dir = tempfile::tempdir().unwrap();
    for profile in ["A", "B"] {
        let archive = dir.path().join(format!("Сеанс {profile}.zip"));
        let output = reader()
            .args([
                "--demo",
                profile,
                "--cycles",
                "5",
                "--fault-every",
                "3",
                "--archive",
            ])
            .arg(&archive)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        let session = load(&archive).unwrap();
        assert_eq!(session.settings.origin, Origin::Emulator);
        assert_eq!(session.settings.profile.as_deref(), Some(profile));
        let stats = analyze(&session).unwrap();
        assert_eq!((stats.tx, stats.rx, stats.crc), (5, 9, 1));
        assert_eq!(output.stdout, stats.summary().as_bytes());

        let copy = dir.path().join(format!("Копия {profile}.zip"));
        let result = reader()
            .arg("--analyze")
            .arg(&archive)
            .arg("--archive")
            .arg(&copy)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
        assert_eq!(result.stdout, output.stdout);
        assert_eq!(load(&copy).unwrap(), session);
    }
}

#[test]
fn existing_outputs_and_invalid_options_are_rejected() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("existing.zip");
    std::fs::write(&path, "keep").unwrap();
    for args in [
        "--demo A --archive existing.zip",
        "--demo B --archive data.bin",
        "--analyze missing.bin",
        "--demo A --analyze input.hex",
        "--demo A --cycles 0",
        "--demo A --fault-every 0",
        "--demo X",
        "--demo A --rate 1200",
        "--analyze a.bin --duration 1",
        "--analyze a.bin --fault-every 1",
        "--demo B --f-path output.bin",
        "--serial missing --archive timed.zip",
        "--serial missing --duration 0 --archive timed.zip",
        "--serial missing --duration 1 --archive timed.zip --f-path output.bin",
        "--serial missing --duration 1 --archive timed.zip --overwrite",
    ] {
        let result = reader()
            .current_dir(dir.path())
            .args(args.split_whitespace())
            .output()
            .unwrap();
        assert!(!result.status.success(), "{args}");
        assert!(!result.stderr.is_empty(), "{args}");
    }
    assert_eq!(std::fs::read(path).unwrap(), b"keep");
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
}
