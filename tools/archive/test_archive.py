"""Reproducible tests. Only write synthetic rows to a temporary directory."""
from contextlib import closing
from hashlib import sha256
from pathlib import Path
import sqlite3
import struct
import tempfile
import unittest

import dom_paradox as px
from import_archive import run


# Synthetic rows encoded independently with pxlib 0.6.9 PX_put_record.
POLL = bytes.fromhex(
    "81c000000000000000800b43b4851f0900c097710000000000c099020000000000"
    "800000000000000000000000000000000000000000000000400bffffffffffff"
    "0000000000000000c092ef8000000000" + "00"*152 + "c06fe00000000000")
HOUR = bytes.fromhex(
    "80c000000000000000800b43b480000000c097910000000000c099220000000000"
    "8000000000000000000000000000000000000000000000003fdd7fffffffffff"
    "0000000000000000c092ef8000000000" + "00"*152 + "c06fe00000000000")
START = bytes.fromhex(
    "c022000000000000c0e5cb5ffd27d27dc0e5cb5ffd27d27d0000000000000000"
    "c0f86a00000000008000000000000000800b43b4")
END = bytes.fromhex(
    "c022000000000000c0e5cb5ffd27d27dc0e5cb6005b05b06c0f8a88000000000"
    "c0f86a0000000000bff0000000000000800b43b5")


def example(template, groups):
    """Build just the Paradox metadata needed for these synthetic rows."""
    data = bytearray(2048)
    if template == "RS0.DB":
        names = ["Nzur", "Nkp", "Date", "Time", "R1", "R2", "R3", "R4", "Rsum"]
        names += [f"D{i+1}" for i in range(16)] + [f"DD{i+1}" for i in range(7)]
        spec = bytes([9, 1, 6, 8, 2, 4, 20, 4] + [6, 8]*28)
        width = 241
    else:
        names = ["NOMF", "VREMP", "VREMS", "RASHOD", "RASHODP", "TIP", "DATE"]
        spec = bytes([6, 8]*6 + [2, 4])
        width = 52
    struct.pack_into("<HHBB", data, 0, width, len(data), 2, 2)
    struct.pack_into("<H", data, 33, len(names))
    data[57] = 12
    data[120:120+len(spec)] = spec
    fields = ("\0".join(names)+"\0").encode("ascii")
    start = 120 + len(spec) + 4*(len(names)+1) + 261
    data[start:start+len(fields)] = fields
    n = len(groups)
    struct.pack_into("<IHHHH", data, 6, sum(map(len, groups)), n, n, int(n > 0), n)
    for i, group in enumerate(groups, 1):
        block = struct.pack("<HHh", i+1 if i < n else 0, i-1, width*(len(group)-1))
        data.extend((block + b"".join(group)).ljust(2048, b"\0"))
    return data


class Archive(unittest.TestCase):
    def setUp(self):
        tmp = tempfile.TemporaryDirectory()
        self.addCleanup(tmp.cleanup)
        self.db = Path(tmp.name) / "checks.sqlite"
        self.src = Path(tmp.name) / "batch"
        self.src.mkdir()
        self.main = self.src / "Март_2022.db"
        self.aux = self.src / "Март_2022_f.db"

    def query(self, sql):
        with closing(sqlite3.connect(self.db)) as db:
            return db.execute(sql).fetchall()

    def test_inventory_and_messages(self):
        year = self.src / "2024"
        year.mkdir()
        line = "05.01.2024 12:00:02  Тест приёма".encode("cp1251") + b"\r\n"
        (year / "Январь_2024.txt").write_bytes(line)
        (year / "Февраль_2024.txt").write_bytes("Тест 2".encode("utf-8-sig"))
        (self.src / "Dom2000.ini").write_bytes(
            "[Настройки]\nЖурнал=1\nИмя журнал=archives".encode("cp1251"))
        (self.src / "Filter0.db").write_bytes(example("FILTER0.DB", []))
        (self.src / "Thumbs.db").write_bytes(b"ignored")
        (self.src / "manifest.txt").write_bytes(b"ignored")
        result = run(self.src, self.db, "A")
        self.assertEqual((result["files"], result["records"], result["messages"]), (4, 0, 2))
        self.assertEqual(run(self.src, self.db, "A")["added"], 0)
        self.assertEqual(self.query("SELECT enabled,configured_path FROM archive_paths"),
                         [(1, "archives")])
        self.assertEqual(self.query("""SELECT logged_at,message,raw_line FROM messages
                                      WHERE logged_at IS NOT NULL"""),
                         [("2024-01-05T12:00:02", "Тест приёма", line)])
        self.assertEqual(self.query("SELECT message FROM messages WHERE logged_at IS NULL"),
                         [("Тест 2",)])
        with closing(sqlite3.connect(self.db)) as db:
            db.execute("PRAGMA query_only=ON")
            db.executescript((Path(__file__).parent / "archive_queries.sql").read_text("utf-8"))
        self.assertEqual(self.query("PRAGMA integrity_check"), [("ok",)])
        self.assertEqual(self.query("PRAGMA foreign_key_check"), [])
        for name, digest in self.query("SELECT path,sha256 FROM files"):
            self.assertEqual(sha256((self.src / name).read_bytes()).hexdigest(), digest)

    def test_pri_cache_is_separate_and_traceable(self):
        data = bytearray(231768)
        struct.pack_into("<H", data, 86962, 2)
        struct.pack_into("<31p", data, 58011 + 31, "Эшкакон".encode("cp1251"))
        struct.pack_into("<i", data, 66620 + 4, 1)
        struct.pack_into("<i", data, 204456 + 4, 1)
        struct.pack_into("<21p", data, 159405 + 21*66, b"Test channel")
        struct.pack_into("<f", data, 19308 + 4*66, 3600.0)
        struct.pack_into("<f", data, 27888 + 4*66, 1000.0)
        struct.pack_into("<f", data, 106040 + 4*64, float("inf"))
        struct.pack_into("<I", data, 66916 + 4*8, 0xffffffff)
        struct.pack_into("<q", data, 86968 + 8*8, 12000)
        struct.pack_into("<d", data, 231512 + 8, 41000.5)
        (self.src / "DOM2000.pri").write_bytes(data)
        (self.src / "1Dom2000.pri").write_bytes(bytes(98072))
        result = run(self.src, self.db, "A")
        self.assertEqual((result["pri_filters"], result["records"]), (1, 0))
        self.assertEqual(self.query("SELECT status FROM pri_snapshots ORDER BY status"),
                         [("empty",), ("state",)])
        self.assertEqual(self.query("""SELECT metric,count(*),sum(configured),count(raw_value)
            FROM pri_values WHERE metric IN ('da','sumr0') GROUP BY metric ORDER BY metric"""),
            [("da", 9, 1, 8), ("sumr0", 4, 1, 4)])
        self.assertEqual(self.query("SELECT raw_value, raw_hex FROM cached_values WHERE channel='D1'"),
                         [(None, "0000807F")])
        self.assertEqual(self.query("""SELECT raw_value,estimated_m3 FROM cached_values
            WHERE channel='R1' AND metric IN ('sumr0','sumrCP') ORDER BY metric"""),
            [(0xffffffff, None), (12000, 12)])
        for off, row in self.query("SELECT byte_offset,raw_bytes FROM pri_values"):
            self.assertEqual(data[off:off+len(row)], row)

    def test_short_pri_layout(self):
        data = bytearray(98072)
        struct.pack_into("<H", data, 29266, 2)
        struct.pack_into("<31p", data, 15211 + 31, "Эшкакон".encode("cp1251"))
        struct.pack_into("<i", data, 70888 + 4, 1)
        struct.pack_into("<21p", data, 59101 + 21*66, b"Channel")
        struct.pack_into("<I", data, 19076 + 4*8, 456)
        (self.src / "Dom2000.pri").write_bytes(data)
        run(self.src, self.db, "B")
        self.assertEqual(self.query("""SELECT confidence,label,raw_value FROM cached_values
            WHERE metric='sumr0' AND configured=1"""), [("inferred_layout", "Channel", 456)])

    def test_multiblock_rows_midnight_and_null(self):
        self.main.write_bytes(example("RS0.DB", [[POLL]*8, [HOUR], [POLL]]))
        self.aux.write_bytes(example("FILTER0.DB", [[START, END]]))
        first = run(self.src, self.db, "A")
        self.assertEqual((first["records"], first["filter_events"]), (10, 2))
        self.assertEqual(run(self.src, self.db, "A")["added"], 0)
        self.assertEqual(self.query("""SELECT channel,value,unit,quality FROM readings
            WHERE row_no=1 AND channel IN ('D1','D3','DD7','R1','R3','R4') ORDER BY channel"""),
            [("D1", -1.25, None, "unverified"), ("D3", 1211.875, None, "unverified"),
             ("DD7", 255, None, "unverified"), ("R1", 1500.25, "м³/ч", "unverified"),
             ("R3", 0, "м³/ч", "unverified"), ("R4", None, "м³/ч", "missing")])
        self.assertEqual(self.query("""SELECT kind,object_no,archive_date,archive_time,poll_at,
            value,unit FROM readings WHERE row_no=9 AND channel='R1'"""),
            [("hour", 2, "2022-03-14", "00:00:00.000", None, 1508.25, "м³")])
        self.assertEqual(self.query("""SELECT kind,filter_no,event_at,start_counter,end_counter
            FROM filter_events ORDER BY row_no"""),
            [("start", 9, "2022-03-14T23:59:30.000", 100000, None),
             ("end", 9, "2022-03-15T00:01:00.000", 100000, 101000)])
        self.assertEqual(self.query("SELECT raw_record FROM records WHERE row_no=9"), [(HOUR,)])
        # Same local filenames and channel labels on two PCs do not identify a shared signal.
        self.assertEqual(run(self.src, self.db, "B")["records"], 20)

    def test_unparseable_line_and_changed_source(self):
        text = self.src / "Март_2022.txt"
        text.write_bytes("другая строка\r\n".encode("cp1251"))
        run(self.src, self.db, "A")
        text.write_bytes(b"edited")
        with self.assertRaisesRegex(ValueError, "изменён"):
            run(self.src, self.db, "A")
        self.assertEqual(self.query("SELECT logged_at,message FROM messages"), [(None, "другая строка")])

    def test_rollback_on_corrupt_input(self):
        (self.src / "Март_2022.txt").write_bytes(b"sample")
        run(self.src, self.db, "A")
        self.main.write_bytes(example("RS0.DB", [[POLL]]))
        self.aux.write_bytes(example("FILTER0.DB", [[START, END]])[:-1])
        with self.assertRaisesRegex(ValueError, "блоков"):
            run(self.src, self.db, "A")
        self.assertEqual(self.query("SELECT COUNT(*) FROM records"), [(0,)])
        self.assertEqual(self.query("SELECT COUNT(*) FROM messages"), [(1,)])
        loop = example("RS0.DB", [[POLL]])
        struct.pack_into("<H", loop, 2048, 1)
        with self.assertRaisesRegex(ValueError, "повторный блок"):
            list(px.records(loop, px.header(loop)))
        bad = example("RS0.DB", [[POLL]])
        bad[120] = 7
        with self.assertRaisesRegex(ValueError, "типы"):
            px.header(bad)
        bad = example("RS0.DB", [[POLL]])
        bad[6] = 2
        with self.assertRaisesRegex(ValueError, "заголовком"):
            list(px.records(bad, px.header(bad)))

    def test_protect_source_and_foreign_databases(self):
        with self.assertRaisesRegex(ValueError, "вне папки"):
            run(self.src, self.src / "output.sqlite", "A")
        with closing(sqlite3.connect(self.db)) as db:
            db.execute("CREATE TABLE unrelated(n)")
        with self.assertRaisesRegex(ValueError, "не принадлежит"):
            run(self.src, self.db, "A")
        self.assertEqual(self.query("SELECT name FROM sqlite_master"), [("unrelated",)])


if __name__ == "__main__":
    unittest.main()
