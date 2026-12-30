"""Cross-platform lifecycle tests for the standalone collector, using no hardware."""
from contextlib import closing
from pathlib import Path
import os
import signal
import sqlite3
import subprocess
import tempfile
import time
import unittest


BIN_DIR = os.environ.get('ELES_BIN_DIR')


@unittest.skipUnless(BIN_DIR, 'Set ELES_BIN_DIR to the Rust binaries directory')
class CollectorProcess(unittest.TestCase):
    def setUp(self):
        folder = tempfile.TemporaryDirectory()
        self.addCleanup(folder.cleanup)
        self.root = Path(folder.name).resolve()
        self.db = self.root / 'Показания с пробелами.sqlite'
        suffix = '.exe' if os.name == 'nt' else ''
        self.app = Path(BIN_DIR).resolve() / ('eles-collector' + suffix)

    def cli(self, *args, success=True):
        result = subprocess.run([self.app, '--db', self.db, *args], cwd=self.root,
                                capture_output=True, timeout=10)
        self.assertEqual(result.returncode == 0, success, result)
        return result.stdout.decode('utf-8')

    def query(self, sql):
        with closing(sqlite3.connect(self.db.as_uri() + '?mode=ro', uri=True)) as conn:
            return conn.execute(sql).fetchall()

    def wait_for(self, sql, expected):
        deadline = time.monotonic() + 5
        while self.query(sql) != expected:
            if time.monotonic() > deadline:
                self.fail((sql, self.query(sql), expected))
            time.sleep(.04)

    def test_existing_database_is_untouched(self):
        self.cli('--status', success=False)
        self.assertFalse(self.db.exists())
        with closing(sqlite3.connect(self.db)) as db:
            db.execute('CREATE TABLE samples(s TEXT)')
        before = self.db.read_bytes()
        self.cli('--demo', '--count', '1', success=False)
        self.assertEqual(before, self.db.read_bytes())
        self.assertEqual(list(self.root.iterdir()), [self.db])

    def test_failures_sequence_wrap_and_restart(self):
        self.cli('--demo', '--interval-ms', '1', '--count', '150', '--fault-every', '7')
        self.assertIn('CRC 21', self.cli('--status'))
        self.assertEqual(self.query('SELECT count(*),sum(d9 IS NULL) FROM samples'), [(129,129)])
        self.assertEqual(self.query('SELECT count(*) FROM counters'), [(150,)])
        self.assertEqual(self.query("SELECT count(*) FROM events WHERE kind='online'"), [(21,)])
        self.assertEqual(self.query('SELECT count(*) FROM counters WHERE seq=0'), [(1,)])
        self.assertTrue(any(x < y for (x,y) in self.query(
            'SELECT seq,lag(seq) over (ORDER BY id) FROM counters')[1:]))
        self.cli('--demo', '--count', '1')
        self.assertEqual(self.query('SELECT run_id,count(*) FROM samples GROUP BY run_id'),
                         [(1,129),(2,1)])
        self.assertEqual(self.query('PRAGMA integrity_check'), [('ok',)])
        self.assertEqual(self.query('PRAGMA foreign_key_check'), [])
        self.cli('--demo', '--count', '1', '--fault-every', '1', success=False)
        self.assertEqual(self.query('SELECT state FROM runs WHERE id=3'), [('error',)])
        self.assertNotIn('R1', self.cli('--status'))

    def test_background_two_profiles_and_stop(self):
        # Cap each child even if the test runner itself is interrupted.
        profiles = []
        try:
            for profile in 'AB':
                # Captured pipes must reach EOF while the worker is still running.
                output = self.cli('--profile', profile, '--demo', '--background',
                                  '--interval-ms', '50', '--count', '200')
                profiles.append(profile)
                self.assertTrue(output.startswith('READY'), output)
            self.wait_for('SELECT count(DISTINCT profile) FROM samples', [(2,)])
            self.assertIn('running', self.cli('--status'))
            self.cli('--demo', '--background', '--count', '2', success=False)
            self.cli('--stop')
            self.wait_for("SELECT state FROM runs WHERE profile='A'", [('stopped',)])
            profiles.remove('A')
            self.assertIn('running', self.cli('--status', '--profile', 'B'))
            self.cli('--profile', 'B', '--stop')
            self.wait_for("SELECT state FROM runs WHERE profile='B'", [('stopped',)])
            profiles.remove('B')
            self.assertEqual(self.query('SELECT DISTINCT profile,length(raw) FROM samples ORDER BY 1'),
                             [('A',31),('B',29)])
        finally:
            for profile in profiles:
                subprocess.run([self.app,'--stop','--profile',profile,'--db',self.db], timeout=3)
            if profiles:
                time.sleep(.7)

    def test_interrupted_worker_can_resume(self):
        # Kill only the private child started by this test, after a durable sample.
        with subprocess.Popen([self.app,'--db',self.db,'--demo','--count','80','--interval-ms','100'],
                              stdout=subprocess.DEVNULL,stderr=subprocess.PIPE) as child:
            try:
                self.assertIn(b'READY', child.stderr.readline())
                self.wait_for('SELECT count(*)>0 FROM samples', [(1,)])
            finally:
                child.kill()
                child.wait(timeout=5)
        self.cli('--demo', '--count', '1')
        self.assertEqual(self.query('SELECT state FROM runs ORDER BY id'),
                         [('interrupted',),('stopped',)])
        self.assertEqual(self.query('SELECT DISTINCT run_id FROM samples ORDER BY run_id'),
                         [(1,),(2,)])
        self.assertEqual(self.query('PRAGMA integrity_check'), [('ok',)])

    def test_supervisor_restarts_failed_session_but_respects_stop(self):
        # Fail only the first synthetic session. The replacement uses the
        # same DB, so a valid worker can prove that it resumed collecting.
        with subprocess.Popen([self.app, '--db', self.db, '--demo', '--supervise',
                               '--interval-ms', '50'], stdout=subprocess.DEVNULL,
                              stderr=subprocess.PIPE) as parent:
            try:
                self.assertIn(b'READY', parent.stderr.readline())
                self.wait_for('SELECT count(*)>0 FROM samples', [(1,)])
                with closing(sqlite3.connect(self.db)) as db:
                    db.execute("""CREATE TRIGGER fail_first BEFORE INSERT ON samples
                                  WHEN NEW.run_id=1
                                  BEGIN SELECT RAISE(FAIL, 'test worker failure'); END""")
                    db.commit()
                self.wait_for("SELECT count(*)>0 FROM samples WHERE run_id=2", [(1,)])
                self.cli('--stop')
                self.assertEqual(parent.wait(timeout=5), 0, parent.stderr.read())
            finally:
                if parent.poll() is None:
                    self.cli('--stop')
                    parent.wait(timeout=5)
        self.assertEqual(self.query("SELECT state FROM runs ORDER BY id"), [('error',), ('stopped',)])
        self.assertEqual(self.query("SELECT count(*) FROM events WHERE kind='error'"), [(1,)])

    def test_supervisor_waits_for_a_busy_database(self):
        # Hold the lock for longer than a new worker waits when opening the
        # database. The replacement must start once the lock is released.
        with subprocess.Popen([self.app, '--db', self.db, '--demo', '--supervise',
                               '--interval-ms', '50'], stdout=subprocess.DEVNULL,
                              stderr=subprocess.PIPE) as parent:
            try:
                self.assertIn(b'READY', parent.stderr.readline())
                self.wait_for('SELECT count(*)>0 FROM samples', [(1,)])
                (worker,), = self.query('SELECT pid FROM runs')
                with closing(sqlite3.connect(self.db)) as other:
                    other.execute('BEGIN IMMEDIATE')
                    # On Windows any other signal also terminates the process.
                    os.kill(worker, getattr(signal, 'SIGKILL', signal.SIGTERM))
                    time.sleep(7)
                    self.assertIsNone(parent.poll())
                    other.rollback()
                self.wait_for("SELECT count(*)>0 FROM samples WHERE run_id=2", [(1,)])
                self.cli('--stop')
                self.assertEqual(parent.wait(timeout=5), 0, parent.stderr.read())
            finally:
                if parent.poll() is None:
                    self.cli('--stop')
                    parent.wait(timeout=5)
        self.assertEqual(self.query('SELECT state FROM runs ORDER BY id'),
                         [('interrupted',), ('stopped',)])

    def test_write_lock_longer_than_sqlite_default_preserves_sample_times(self):
        # A second writer blocks both the heartbeat and samples for longer
        # than sqlite3's old five-second timeout. No restart or port is needed.
        with subprocess.Popen([self.app, '--db', self.db, '--demo', '--count', '600',
                               '--interval-ms', '50'], stdout=subprocess.DEVNULL,
                              stderr=subprocess.PIPE) as child:
            try:
                self.assertIn(b'READY', child.stderr.readline())
                self.wait_for('SELECT count(*)>0 FROM samples', [(1,)])
                with closing(sqlite3.connect(self.db)) as other:
                    other.execute('BEGIN IMMEDIATE')
                    start = time.time_ns() // 1_000_000
                    time.sleep(5.7)
                    end = time.time_ns() // 1_000_000
                    other.commit()
                self.wait_for("SELECT count(*) FROM events WHERE kind='db_recovered'", [(1,)])
                self.cli('--stop')
                self.assertEqual(child.wait(timeout=4), 0, child.stderr.read())
            finally:
                if child.poll() is None:
                    child.kill()
                    child.wait(timeout=5)
        self.assertEqual(self.query("SELECT state,dropped_samples FROM runs"), [('stopped', 0)])
        self.assertEqual(self.query("SELECT count(*) FROM events WHERE kind='db_loss'"), [(0,)])
        self.assertEqual(self.query("SELECT count(*) FROM events WHERE kind='error'"), [(0,)])
        samples = self.query('SELECT seq,at_ms FROM samples ORDER BY id')
        self.assertGreater(sum(start < at < end for _, at in samples), 5)
        self.assertEqual([seq for seq, _ in samples], [(2*i) % 256 for i in range(len(samples))])
        self.assertEqual(self.query('SELECT seq FROM counters ORDER BY id'),
                         [(seq,) for seq, _ in samples])


if __name__ == '__main__':
    unittest.main()
