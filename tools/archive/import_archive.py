"""One-way, offline import of DOM2000 archive copies. Python 3.10+, stdlib."""
import argparse
from configparser import ConfigParser, Error as IniError
from contextlib import closing
from datetime import datetime
from hashlib import sha256
from pathlib import Path
import re
import sqlite3
from unicodedata import normalize

import dom_paradox as px
import pri_state

HERE = Path(__file__).resolve().parent
APP_ID = int.from_bytes(b"DOM2", "big")
VERSION = 1
MONTH_TEXT = re.compile(r"[^_]+_\d{4}\.txt", re.I)
LOG_TIME = re.compile(r"^(\d{1,2}\.\d{1,2}\.\d{4} +\d{1,2}:\d{2}:\d{2})\s+(.*)$")
TEMPLATES = {"rs0.db", "zurnal.db", "filter0.db"}


def register(db, profile, path, data, kind, role):
    """Treat a copy as immutable. A changed file must not erase the old one."""
    checksum = sha256(data).hexdigest()
    old = db.execute("SELECT id,sha256 FROM files WHERE profile=? AND path=?",
                     (profile, path)).fetchone()
    if old:
        if old[1] != checksum:
            raise ValueError(f"{path} изменён. Для другой версии укажите новый --output")
        return old[0], False
    cursor = db.execute(
        "INSERT INTO files(profile,path,size_bytes,sha256,kind,role) VALUES(?,?,?,?,?,?)",
        (profile, path, len(data), checksum, kind, role))
    return cursor.lastrowid, True


def import_table(db, file_id, data, h):
    db.execute("""UPDATE files SET header_bytes=?, record_bytes=?, blocks=?,
                  declared_rows=? WHERE id=?""", (h.size, h.width, h.blocks, h.count, file_id))
    db.executemany("INSERT INTO db_fields VALUES(?,?,?,?,?)", (
        (file_id, i+1, name, data[120+2*i], data[121+2*i]) for i, name in enumerate(h.names)))
    n = 0
    for n, offset, row in px.records(data, h):
        try:
            if h.kind == "measurements":
                kind, obj, d, t, values = px.measurement(row)
                cur = db.execute("""INSERT INTO records
                    (file_id,row_no,byte_offset,object_no,kind,archive_date,archive_time,raw_record)
                    VALUES(?,?,?,?,?,?,?,?)""", (file_id, n, offset, obj, kind, d, t, row))
                db.executemany("INSERT INTO record_values VALUES(?,?,?)",
                               ((cur.lastrowid, key, value)
                                for key, value in zip(px.CHANNELS, values, strict=True)))
            else:
                db.execute("INSERT INTO filter_events VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
                           (file_id, n, offset, *px.filter_event(row), row))
        except (ValueError, OverflowError) as err:
            raise ValueError(f"строка {n}, байт {offset}: {err}") from err
    return n


def import_messages(db, file_id, data):
    encoding = "utf-8-sig" if data.startswith(b"\xef\xbb\xbf") else "cp1251"
    n = 0
    for n, raw in enumerate(data.splitlines(keepends=True), 1):
        message = raw.decode(encoding).rstrip("\r\n")
        stamp = None
        match = LOG_TIME.match(message)
        if match:
            try:
                stamp = datetime.strptime(match[1], "%d.%m.%Y %H:%M:%S").isoformat()
                message = match[2]
            except ValueError:
                pass  # Preserve an unrecognised line as-is, with no fabricated date.
        db.execute("INSERT INTO messages VALUES(?,?,?,?,?,?)",
                   (file_id, n, stamp, message, encoding, raw))
    return n


def import_settings(db, file_id, data):
    ini = ConfigParser(interpolation=None, strict=False)
    ini.read_string(data.decode("cp1251"))
    enabled = ini.getboolean("Настройки", "Журнал", fallback=None)
    path = ini.get("Настройки", "Имя журнал", fallback=None)
    db.execute("INSERT INTO archive_paths VALUES(?,?,?)", (file_id, enabled, path))
    return 1


def sources(folder):
    for p in sorted(folder.rglob("*")):
        if p.is_symlink() or not p.is_file():
            continue
        name = p.name.casefold()
        if name.endswith(".db") and name != "thumbs.db":
            yield p, "paradox", "template" if name in TEMPLATES else "monthly"
        elif MONTH_TEXT.fullmatch(name):
            yield p, "journal", "monthly"
        elif name in {"dom2000.pri", "1dom2000.pri"}:
            yield p, "pri", "state"
        elif name in {"dom2000.ini", "1dom2000.ini"}:
            yield p, "settings", "config"


def import_folder(db, folder, profile):
    scanned = 0
    for p, kind, role in sources(folder):
        rel = p.relative_to(folder)
        name = normalize("NFC", rel.as_posix())
        scanned += 1
        data = p.read_bytes()
        try:
            h = None
            if kind == "paradox":
                h = px.header(data)
                kind = h.kind
            fid, fresh = register(db, profile, name, data, kind, role)
            if not fresh:
                continue
            if h:
                count = import_table(db, fid, data, h)
            elif kind == "pri":
                pri_state.insert_state(db, fid, data)
                count = db.execute("SELECT COUNT(*) FROM pri_snapshots WHERE file_id=? "
                                   "AND status='state'", (fid,)).fetchone()[0]
            elif kind == "settings":
                count = import_settings(db, fid, data)
            else:
                count = import_messages(db, fid, data)
            db.execute("UPDATE files SET rows_read=? WHERE id=?", (count, fid))
        except (ValueError, OverflowError, IniError) as err:
            raise ValueError(f"{name}: {err}") from err
    if not scanned:
        raise ValueError("В выбранной папке нет файлов DOM2000")


def run(folder, output, profile):
    folder, output = Path(folder).resolve(), Path(output).resolve()
    if not folder.is_dir():
        raise ValueError(f"Нет папки {folder}")
    if output.is_relative_to(folder):
        raise ValueError("База должна находиться вне папки с исходными данными")
    if not profile or not profile.strip():
        raise ValueError("Для отдельной копии архива укажите --profile, например A или B")
    if output.suffix.lower() not in (".sqlite", ".sqlite3", ".db"):
        raise ValueError("Ожидается имя базы с расширением .sqlite, .sqlite3 или .db")
    output.parent.mkdir(exist_ok=True, parents=True)
    with closing(sqlite3.connect(output)) as db, db:
        db.execute("PRAGMA foreign_keys=ON")
        app = db.execute("PRAGMA application_id").fetchone()[0]
        version = db.execute("PRAGMA user_version").fetchone()[0]
        tables = db.execute("SELECT COUNT(*) FROM sqlite_master").fetchone()[0]
        if (tables or app or version) and (app, version) != (APP_ID, VERSION):
            raise ValueError("Выбранная база не принадлежит этому импортёру или имеет другую версию")
        # executescript starts by committing earlier work. Begin inside the script
        # so the schema, all files and all rows commit or roll back together.
        db.executescript(f"BEGIN IMMEDIATE; PRAGMA application_id={APP_ID}; "
                         f"PRAGMA user_version={VERSION};\n"
                         + (HERE / "archive.sql").read_text("utf-8") + pri_state.SQL)
        before = db.execute("SELECT COUNT(*) FROM files").fetchone()[0]
        import_folder(db, folder, profile.strip())
        if db.execute("PRAGMA foreign_key_check").fetchone() or (
                db.execute("PRAGMA integrity_check").fetchall() != [("ok",)]):
            raise ValueError("SQLite не прошла проверку целостности")
        counts = {t: db.execute(f"SELECT COUNT(*) FROM {t}").fetchone()[0]
                  for t in ("files", "records", "filter_events", "messages",
                            "pri_values", "pri_filters")}
        counts["added"] = counts["files"] - before
    return counts


def main():
    parser = argparse.ArgumentParser(description="Чтение локальных копий DOM2000 в SQLite")
    parser.add_argument("--input", type=Path, required=True, help="Папка с копией архивов")
    parser.add_argument("--output", type=Path, required=True, help="База за пределами исходников")
    parser.add_argument("--profile", required=True, help="Отдельный код источника для внешней папки, например A")
    args = parser.parse_args()
    try:
        counts = run(args.input, args.output, args.profile)
    except (ValueError, OSError, sqlite3.Error) as err:
        parser.exit(1, f"Импорт отменён. {err}\n")
    print(args.output.resolve())
    print(f"Добавлено файлов: {counts['added']}. Всего в базе: {counts['files']}.")
    print(f"Paradox: записи опросов и итогов {counts['records']}, "
          f"события промывок {counts['filter_events']}. Текстовый журнал: {counts['messages']}.")
    print(f"Поля состояния PRI {counts['pri_values']}, сохранённые старты {counts['pri_filters']}.")


if __name__ == "__main__":
    main()
