"""Verify the synthetic archive generated in a temporary directory."""
from contextlib import closing
from pathlib import Path
import sqlite3
import tempfile
import unittest

from generate_demo import CHANNELS, DAY, DAYS, generate


class DemoArchive(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        tmp = tempfile.TemporaryDirectory()
        cls.addClassCleanup(tmp.cleanup)
        output = Path(tmp.name) / "demo.sqlite"
        generate(output)
        cls.db = sqlite3.connect(output.as_uri() + "?mode=ro", uri=True)
        cls.addClassCleanup(cls.db.close)

    def test_calendar_and_schema(self):
        meta = dict(self.db.execute("SELECT key,value FROM meta"))
        self.assertEqual(self.db.execute("PRAGMA user_version").fetchone(), (1,))
        self.assertEqual((meta["kind"], meta["start"], meta["minutes"], meta["step_seconds"]),
                         ("eshkakon-demo", "2025-06-01", "43200", "60"))
        fields = [r[1] for r in self.db.execute("PRAGMA table_info(samples)")]
        self.assertEqual(fields, ("minute online_a online_b turbid washing standby "
                                  "a_d1 b_d3 a_d2 a_d4 a_d7 a_d8 a_d5 a_d6 "
                                  "b_d6 b_d5 b_d7 b_d8 b_d9 a_r1 a_r2 a_r3 a_r4 "
                                  "b_r1 b_r2 b_r3 b_r4").split())
        self.assertEqual(self.db.execute("""
            SELECT COUNT(*),MIN(minute),MAX(minute),MIN(recorded_at),MAX(recorded_at)
            FROM timeline""").fetchone(),
            (43_200, 0, 43_199, "2025-06-01T00:00:00", "2025-06-30T23:59:00"))
        self.assertEqual(self.db.execute("PRAGMA integrity_check").fetchall(), [("ok",)])
        self.assertEqual(self.db.execute("PRAGMA foreign_key_check").fetchall(), [])

    def test_each_outage_matches_its_channels_and_log(self):
        for source in ("a", "b"):
            names = [name for name in CHANNELS if name.startswith(source)]
            invalid = " OR ".join(f"({name} IS NOT NULL) != online_{source}" for name in names)
            self.assertIsNone(self.db.execute(f"SELECT minute FROM samples WHERE {invalid}").fetchone())
        changes = self.db.execute("""
            SELECT s.minute, e.kind, s.online_a, s.online_b, s.turbid
            FROM samples s JOIN samples p ON p.minute=s.minute-1
            LEFT JOIN events e ON e.minute=s.minute
            WHERE (s.online_a,s.online_b,s.turbid) != (p.online_a,p.online_b,p.turbid)
        """).fetchall()
        self.assertEqual(len(changes), DAYS * 6)
        for t, kind, a, b, peak in changes:
            self.assertEqual(kind, "loss" if not (a and b) else "warning" if peak else "restored", t)
        self.assertEqual(self.db.execute("SELECT COUNT(*) FROM events").fetchone(), (900,))
        self.assertIsNone(self.db.execute("""
            SELECT minute FROM samples WHERE online_a=0 AND
                (washing IS NOT NULL OR standby IS NOT NULL)""").fetchone())

    def test_daily_washes(self):
        by_day = self.db.execute("""
            SELECT COUNT(*), COUNT(DISTINCT filter_no)
            FROM washes GROUP BY start_minute / 1440""").fetchall()
        self.assertEqual(by_day, [(12, 12)] * DAYS)
        previous = -1
        for start, end, no, volume in self.db.execute("SELECT * FROM washes ORDER BY start_minute"):
            self.assertGreaterEqual(start, previous)
            self.assertTrue(5 <= end - start <= 12)
            count, total = self.db.execute("""
                SELECT COUNT(*), SUM(a_r3) / 60.0 FROM samples
                WHERE minute>=? AND minute<? AND washing=? AND a_r3>0 AND standby IS NULL
            """, (start, end, no)).fetchone()
            self.assertEqual(count, end - start)
            self.assertAlmostEqual(total, volume)
            self.assertEqual(self.db.execute("""
                SELECT COUNT(*) FROM events WHERE minute IN (?,?) AND kind='wash' AND filter_no=?
            """, (start, end, no)).fetchone(), (2,))
            previous = end
        self.assertIsNone(self.db.execute(
            "SELECT minute FROM samples WHERE washing IS NULL AND a_r3>0").fetchone())

    def test_featured_day(self):
        base = 14 * DAY
        self.assertEqual(self.db.execute(
            "SELECT filter_no,end_minute,volume_m3 FROM washes WHERE start_minute=?",
            (base + 600,)).fetchone(), (9, base + 608, 26.7))
        self.assertEqual(self.db.execute(
            "SELECT standby,washing,a_r3 FROM samples WHERE minute=?",
            (base + 608,)).fetchone(), (9, None, 0.0))
        for condition, start, end in [
            ("online_a=0", 670, 685), ("online_b=0", 855, 870),
            ("turbid=1", 960, 990), ("a_r4>0", 520, 585), ("b_r4>0", 765, 835),
        ]:
            minutes = self.db.execute(f"""SELECT minute % 1440 FROM samples
                WHERE minute>=? AND minute<? AND {condition} ORDER BY minute""",
                (base, base + DAY))
            self.assertEqual([m for m, in minutes], list(range(start, end)))

    def test_regeneration_and_no_overwrite(self):
        with tempfile.TemporaryDirectory() as d:
            output = Path(d) / "copy.sqlite"
            output.write_bytes(b"keep")
            with self.assertRaises(FileExistsError):
                generate(output)
            self.assertEqual(output.read_bytes(), b"keep")
            path = Path(d) / "synthetic.sqlite"
            generate(path)
            with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as other:
                for table in ("meta", "washes", "events", "samples"):
                    query = f"SELECT * FROM {table} ORDER BY 1"
                    self.assertTrue(all(a == b for a, b in zip(self.db.execute(query),
                                                               other.execute(query), strict=True)))


if __name__ == "__main__":
    unittest.main()
