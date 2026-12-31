use super::*;
use std::fs;

fn pack(path: &Path, entries: &[(&str, &[u8])]) {
    let mut zip = ZipWriter::new(File::create_new(path).unwrap());
    for (name, bytes) in entries {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(bytes).unwrap();
    }
    zip.finish().unwrap();
}

#[test]
fn emulator_bytes_and_timings_survive_a_round_trip_without_clobbering() {
    let dir = tempfile::tempdir().unwrap();
    for profile in ['A', 'B'] {
        let path = dir.path().join(format!("Сеанс {profile}.zip"));
        let session = crate::demo(profile, 5, Some(3)).unwrap();
        let summary = crate::analyze(&session).unwrap().summary();
        save(&path, &session, &summary).unwrap();
        assert!(save(&path, &Session::default(), "other").is_err());
        let again = load(&path).unwrap();
        assert_eq!(again, session);
        assert_eq!(crate::analyze(&again).unwrap().summary(), summary);
    }
    assert_eq!(dir.path().read_dir().unwrap().count(), 2);
}

#[test]
fn raw_binary_and_hex_do_not_invent_direction_or_time() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("capture.bin");
    fs::write(&path, []).unwrap();
    assert!(load(&path).unwrap().chunks.is_empty());
    let bytes = [0xaa, 0x55, 0x04, 0x00, 0x00];
    fs::write(&path, bytes).unwrap();
    let raw = load(&path).unwrap();
    let hex = dir.path().join("record.HEX");
    fs::write(&hex, "\u{feff} AA55 0x04\r\n00 00").unwrap();
    assert_eq!(load(&hex).unwrap().chunks, raw.chunks);
    let chunk = &raw.chunks[0];
    assert_eq!(chunk.direction, Direction::Unknown);
    assert_eq!(chunk.at_us, None);
    assert_eq!(chunk.bytes, bytes);
}

#[test]
fn hex_rows_are_timed_chunks_and_bad_inputs_fail_as_a_whole() {
    let session = import::hex(b"0 TX AA 12\n125 RX ff 00\n125 TX 55").unwrap();
    assert_eq!(session.chunks.len(), 3);
    assert_eq!(session.chunks[1].direction, Direction::Rx);
    assert_eq!(session.chunks[1].at_us, Some(125));
    for raw in [
        "AB C",
        "AA FE\nZZ",
        "0 TX",
        "1 TX 00\n0 RX 00",
        "AA\n1 TX BB",
        "0 RX AA\nBB",
    ] {
        assert!(import::hex(raw.as_bytes()).is_err());
    }
}

#[test]
fn dom2000_logs_keep_original_encoding_and_unknown_tail_and_use_relative_time() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("Март_2025.txt");
    let bytes = encoding_rs::WINDOWS_1251
        .encode(concat!(
            "1.03.2025 23:59:49  Программа работает!  AA 00\r\n",
            "1.03.2025 23:59:50  !  AA 12 1A 01 00 AA 55 00\r\n",
            "2.03.2025  !  AA 12 1A 07 00 00 00\r\n",
            "2.03.2025 0:00:10  CRC1?(FA)   AA 12 1A 02 00 FF 00\r\n",
            "2.03.2025 0:00:11  CRC2(1021)   AA 12 1A 02 00 04 00 04\r\n",
            "2.03.2025 0:00:13  ! AA 1"
        ))
        .0;
    fs::write(&path, &bytes).unwrap();
    let logs = load(&path).unwrap();
    assert_eq!(logs.settings.origin, Origin::Dom2000);
    assert_eq!(logs.settings.started_unix_ms, None);
    assert_eq!(logs.logs[0].bytes, bytes.as_ref());
    assert_eq!(logs.chunks.len(), 4);
    assert_eq!(
        logs.chunks[0].bytes,
        [0xaa, 0x12, 0x1a, 1, 0, 0xaa, 0x55, 0]
    );
    assert_eq!(logs.chunks[0].direction, Direction::Rx);
    assert_eq!(logs.chunks[1].at_us, Some(10_000_000), "Exactly midnight");
    assert_eq!(logs.chunks[2].at_us, Some(20_000_000));
    let out = path.with_extension("zip");
    save(&out, &logs, "Тест").unwrap();
    assert_eq!(load(&out).unwrap(), logs);
}

#[test]
fn bat_sources_are_kept_separate_without_a_fake_common_clock() {
    let temp = tempfile::tempdir().unwrap();
    let zip = temp.path().join("DOM2000-logs-test.zip");
    let row = b"1.03.2025 7:00:01  !  AA 12 1A 00\r\n";
    pack(
        &zip,
        &[
            (
                "manifest.txt",
                b"\xef\xbb\xbfDOM2000  test\r\nFiles: 2  Skips: 1\r\n",
            ),
            ("source-01/2025/Март_2025.txt", row),
            ("source-02/2025/Март_2025.txt", row),
            ("source-02/2025/Копия Март_2025.txt", row),
        ],
    );
    let s = load(&zip).unwrap();
    assert_eq!(s.logs.len(), 2);
    assert_ne!(s.logs[0].name, s.logs[1].name);
    assert_eq!(s.chunks.len(), 2);
    assert!(s.chunks.iter().all(|c| c.at_us.is_none()));
    assert!(s.settings.notes.iter().any(|n| n.contains("пропуск")));
    assert!(s.settings.notes.iter().any(|n| n.contains("копия")));
    let empty = temp.path().join("empty.txt");
    fs::write(&empty, "13.03.2013 15:28:21  Программа закрыта.").unwrap();
    assert!(load(&empty).unwrap().chunks.is_empty());
}

#[test]
fn reject_tampered_archives_even_with_consistent_zip_crc() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("demo.zip");
    save(&path, &import::hex(b"0 TX 00").unwrap(), "").unwrap();
    let files = read_zip(File::open(&path).unwrap()).unwrap();
    let mut wrong_data = files.clone();
    wrong_data.get_mut("raw/data.bin").unwrap().push(0);
    assert!(
        restore(wrong_data)
            .unwrap_err()
            .to_string()
            .contains("SHA-256")
    );
    let mut future = files.clone();
    let mut m: Manifest = serde_json::from_slice(&files["manifest.json"]).unwrap();
    m.version = 2;
    future.insert("manifest.json".into(), serde_json::to_vec(&m).unwrap());
    assert!(restore(future).is_err());
    let mut broken = files;
    let events = br#"{"at_us":0,"direction":"tx","offset":1,"length":1}"#;
    m.version = 1;
    m.sha256.insert("events.jsonl".into(), digest(events));
    broken.insert("events.jsonl".into(), events.to_vec());
    broken.insert("manifest.json".into(), serde_json::to_vec(&m).unwrap());
    assert!(restore(broken).is_err());
}

#[test]
fn an_archive_too_large_to_reopen_is_not_published() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("large.zip");
    let session = import::hex(b"0 TX 00").unwrap();
    let error = write_archive(&path, &session, "", 100).unwrap_err();
    assert!(error.to_string().contains("Архив больше"));
    assert_eq!(dir.path().read_dir().unwrap().count(), 0);
    write_archive(&path, &session, "", MAX_ZIP as u64).unwrap();
    let error = save(&path, &session, "").unwrap_err();
    assert!(error.contains("другое имя"));
}

#[test]
fn reject_unsafe_names_duplicates_in_zip_and_oversized_raw_files() {
    let temp = tempfile::tempdir().unwrap();
    let bad = temp.path().join("bad.zip");
    pack(&bad, &[("../secret.txt", b"")]);
    assert!(read_zip(File::open(&bad).unwrap()).is_err());
    let dupe = temp.path().join("duplicate.zip");
    pack(&dupe, &[("a.txt", b"a"), ("A.txt", b"b")]);
    assert!(read_zip(File::open(&dupe).unwrap()).is_err());
    let path = temp.path().join("large.raw");
    File::create_new(&path)
        .unwrap()
        .set_len(MAX_BYTES as u64 + 1)
        .unwrap();
    assert!(load(&path).is_err());
}
