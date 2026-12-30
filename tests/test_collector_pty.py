"""Black-box checks over a private pair of pseudo-terminals on Linux and macOS.

Requires Python 3.10+ with SQLite 3.37+ for STRICT tables.

    cargo build --locked -p eshkakon-collector --bins --features bench-poll --target-dir target/bench
    ELES_BIN_DIR=target/bench/debug python3 tests/test_collector_pty.py -v

Port paths are private pseudo-terminals or a temporary symlink to one.
"""
from contextlib import ExitStack, contextmanager, closing
from pathlib import Path
import binascii
import os
import select
import sqlite3
import struct
import subprocess
import sys
import tempfile
import time
import unittest


BIN_DIR = os.environ.get("ELES_BIN_DIR")
ESCAPED = (0xAA, 0x55, 0xBB, 0xCC)


@contextmanager
def virtual_port():
    import tty

    master, slave = os.openpty()
    try:
        # Keep the slave alive while both processes start. Raw mode prevents
        # local echo, newline translation and interpretation of control bytes.
        tty.setraw(slave)
        yield master, os.ttyname(slave)
    finally:
        os.close(slave)
        os.close(master)


def send_fragments(fd, wire):
    """Split the header, an escape pair if present, and the final byte."""
    split = {1, 3, len(wire) - 1, len(wire)}
    if b"\x55" in wire:
        split.add(wire.index(b"\x55") + 1)
    start = 0
    for stop in sorted(split):
        if start:
            time.sleep(0.007)
        while start < stop:
            start += os.write(fd, wire[start:stop])


def frame(fd):
    """Consume exactly one frame even when two were written together."""
    deadline = time.monotonic() + 3
    data = bytearray()
    wire = bytearray()
    escape = False
    while len(data) < 5 or len(data) < data[4] + 7:
        if not select.select([fd], [], [], max(0, deadline - time.monotonic()))[0]:
            raise TimeoutError(f"Incomplete frame {wire.hex()}")
        chunk = os.read(fd, 1)
        if not chunk:
            raise EOFError("PTY closed during a frame")
        byte = chunk[0]
        wire.append(byte)
        if not data:
            if byte != 0xAA:
                raise ValueError(f"Bad start byte {byte:#x}")
        elif escape:
            if not 1 <= byte <= 4:
                raise ValueError(f"Bad escape {wire.hex()}")
            byte = ESCAPED[byte - 1]
            escape = False
        elif byte == 0x55:
            escape = True
            continue
        elif byte in ESCAPED:
            raise ValueError(f"Unescaped byte {wire.hex()}")
        data.append(byte)
    if binascii.crc_hqx(data[:-2], 0) != int.from_bytes(data[-2:], "little"):
        raise ValueError(f"Source produced an invalid checksum {wire.hex()}")
    return bytes(data), bytes(wire)


def passive_reply(seq, payload, *, to=0x12):
    """Synthetic incoming telemetry only, with the reserved bytes escaped."""
    data = bytes([0xAA, to, 0x1A, seq, len(payload)]) + payload
    data += struct.pack("<H", binascii.crc_hqx(data, 0))
    wire = bytearray(data[:1])
    for byte in data[1:]:
        if byte in ESCAPED:
            wire.extend((0x55, ESCAPED.index(byte) + 1))
        else:
            wire.append(byte)
    return wire


@unittest.skipUnless(sys.platform in ("darwin", "linux"), "Requires POSIX pseudo-terminals")
@unittest.skipUnless(BIN_DIR, "Set ELES_BIN_DIR to the Rust binaries directory")
class CollectorPTY(unittest.TestCase):
    def setUp(self):
        self.stack = ExitStack()
        self.addCleanup(self.stack.close)
        self.folder = Path(self.stack.enter_context(tempfile.TemporaryDirectory())).resolve()
        self.db = self.folder / "line.sqlite"

    def start(self, binary, port, profile, *options, ready=True):
        executable = Path(BIN_DIR).resolve() / binary
        process = subprocess.Popen(
            [executable, "--port", port, "--profile", profile, *options],
            cwd=self.folder, stdin=subprocess.DEVNULL, stdout=subprocess.DEVNULL,
            stderr=subprocess.PIPE)

        def cleanup():
            if process.poll() is None:
                process.kill()
            process.wait(timeout=3)
            process.stderr.close()

        self.stack.callback(cleanup)
        if ready:
            deadline = time.monotonic() + 5
            log = bytearray()
            while b"READY" not in log:
                timeout = max(0, deadline - time.monotonic())
                if not select.select([process.stderr], [], [], timeout)[0]:
                    self.fail(f"{binary} not ready. {log!r}")
                block = os.read(process.stderr.fileno(), 4096)
                if not block:
                    self.fail(f"{binary} stopped before READY. {log.decode(errors='replace')}")
                log.extend(block)
        return process

    def finish(self, process, terminate=False):
        if terminate:
            self.assertIsNone(process.poll(), "Process exited before SIGTERM")
            process.terminate()
        _, error = process.communicate(timeout=4)
        self.assertEqual(process.returncode, 0, error.decode(errors="replace"))

    def read_db(self, mode, profile, port):
        db = self.stack.enter_context(closing(
            sqlite3.connect(self.db.as_uri() + "?mode=ro", uri=True)))
        self.assertEqual(db.execute("PRAGMA application_id").fetchone(), (0x454C4553,))
        self.assertEqual(db.execute("PRAGMA user_version").fetchone(), (1,))
        self.assertEqual(db.execute("PRAGMA integrity_check").fetchall(), [("ok",)])
        self.assertEqual(db.execute("PRAGMA foreign_key_check").fetchall(), [])
        self.assertEqual(db.execute("""
            SELECT mode,profile,port,state,stopped_ms >= started_ms
            FROM config CROSS JOIN runs""").fetchall(), [(mode, profile, port, "stopped", 1)])
        self.assertIsNone(db.execute("SELECT id FROM samples WHERE d9 IS NOT NULL").fetchone())
        return db

    def test_fragmented_poll_recovers_after_one_bad_crc(self):
        client, collector_path = self.stack.enter_context(virtual_port())
        server, emulator_path = self.stack.enter_context(virtual_port())
        emulator = self.start("eles-emulator", emulator_path, "A")
        collector = self.start("eles-collector", collector_path, "A", "--db", self.db,
                               "--poll", "--interval-ms", "450", "--timeout-ms", "300",
                               "--count", "4", ready=False)
        samples, counters = [], []
        requests = []
        # Acknowledgements may consume sequence numbers. Compare SQLite
        # against the actual requests and untouched payloads seen on the wire.
        deadline = time.monotonic() + 10
        while len(requests) < 4:
            self.assertLess(time.monotonic(), deadline, "Expected four polls")
            request, wire = frame(client)
            self.assertEqual(request[1:3], b"\x1a\x12")
            self.assertEqual(request[6:-2], bytes((0, 0, 3, 9)))
            self.assertIn(request[5], (0, 1))
            send_fragments(server, wire)
            if request[5] == 0:
                continue
            seq = request[3]
            self.assertNotIn(seq, requests)
            requests.append(seq)
            for kind in (1, 0x80):
                reply, wire = frame(server)
                self.assertEqual(reply[1:4], bytes((0x12, 0x1A, seq)))
                self.assertEqual(reply[5], kind)
                if kind == 1 and len(requests) == 2:
                    # Change only the final checksum octet, preserving its
                    # encoded length and a valid escape pair if applicable.
                    choices = (1, 2) if wire[-2] == 0x55 else (0, 1)
                    changed = choices[1] if wire[-1] == choices[0] else choices[0]
                    wire = wire[:-1] + bytes([changed])
                else:
                    rows = samples if kind == 1 else counters
                    rows.append((seq, "A", reply[5:-2]))
                send_fragments(client, wire)
        self.finish(collector)
        while select.select([client], [], [], 0)[0]:
            trailing, _ = frame(client)
            self.assertEqual(trailing[5], 0, "Only ACKs may follow the last poll")
        self.finish(emulator, terminate=True)

        db = self.read_db("poll", "A", collector_path)
        self.assertEqual(db.execute("SELECT seq,profile,raw FROM samples ORDER BY id").fetchall(),
                         samples)
        self.assertEqual(db.execute("SELECT seq,profile,raw FROM counters ORDER BY id").fetchall(),
                         counters)
        self.assertEqual(db.execute("SELECT COUNT(*) FROM events WHERE kind='crc'").fetchone(), (1,))
        self.assertEqual(db.execute("SELECT c1,c2,c3,c4 FROM counters ORDER BY id").fetchall(),
                         [struct.unpack_from("<4I", raw, 3) for _, _, raw in counters])
        factors = (5, 5, 1.1, 10)
        for raw, *flows in db.execute("SELECT raw,r1,r2,r3,r4 FROM samples"):
            for value, word, k in zip(flows, struct.unpack_from("<4H", raw, 5), factors, strict=True):
                self.assertAlmostEqual(value, word * k)
        for raw, *totals in db.execute("SELECT raw,v1,v2,v3,v4 FROM counters"):
            for value, word, k in zip(totals, struct.unpack_from("<4I", raw, 3), factors, strict=True):
                self.assertAlmostEqual(value, word * k / 3600)

    def test_passive_is_silent_and_stops_cleanly(self):
        port, slave = self.stack.enter_context(virtual_port())
        passive = self.start("eles-collector", slave, "B", "--db", self.db)
        # Include every escaped octet, an escaped sequence number and a
        # counter greater than the largest signed 32-bit integer.
        values = struct.pack("<5B12H", 1, 0, 0, 0xEE, 0xFE, *ESCAPED, *range(100, 108))
        totals = struct.pack("<3B4I", 0x80, 0, 0, 100, 200, 0, 3_000_000_000)
        send_fragments(port, passive_reply(0xAA, values))
        send_fragments(port, passive_reply(0xAA, totals))
        self.assertFalse(select.select([port], [], [], 0.6)[0], "Passive mode transmitted bytes")
        self.finish(passive, terminate=True)
        self.assertFalse(select.select([port], [], [], 0)[0], "Transmit on shutdown")
        db = self.read_db("passive", "B", slave)
        self.assertEqual(db.execute("SELECT seq,profile,raw,d9,washing,overflow FROM samples").fetchall(),
                         [(0xAA, "B", values, None, 257, 1)])
        self.assertEqual(db.execute("SELECT seq,profile,raw,c3,c4 FROM counters").fetchall(),
                         [(0xAA, "B", totals, 0, 3_000_000_000)])
        d3, d5, v3, v4 = db.execute(
            "SELECT d3,d5,v3,v4 FROM samples JOIN counters USING(seq,profile)").fetchone()
        self.assertAlmostEqual(d3, 102 * 13 * 2500 / (150 * 16 * 65535) - 13 / 4 + 1148.02)
        self.assertAlmostEqual(d5, 104 * 50 * 2500 / (95 * 16 * 65535) - 50 / 4 - 50)
        self.assertEqual((v3, v4), (0, 3_500_000))

    def test_missing_port_reconnects_and_rejects_mismatched_profile(self):
        port, slave = self.stack.enter_context(virtual_port())
        alias = self.folder / "line"
        worker = self.start("eles-collector", alias, "B", "--db", self.db)
        alias.symlink_to(slave)
        db = self.stack.enter_context(closing(
            sqlite3.connect(self.db.as_uri() + "?mode=ro", uri=True)))
        deadline = time.monotonic() + 6
        while not db.execute("SELECT 1 FROM events WHERE kind='open'").fetchall():
            self.assertLess(time.monotonic(), deadline, "Collector did not reopen the port")
            time.sleep(.05)
        payload = struct.pack("<5B12H", 1, 0, 0, 0xFF, 0xFF, *range(12))
        send_fragments(port, passive_reply(41, payload + bytes(2)))  # A-size block on B
        send_fragments(port, passive_reply(42, payload))
        while not db.execute("SELECT 1 FROM samples").fetchall():
            self.assertLess(time.monotonic(), deadline)
            time.sleep(.03)
        self.finish(worker, terminate=True)
        db = self.read_db('passive', 'B', str(alias))
        self.assertEqual(db.execute("SELECT seq FROM samples").fetchall(), [(42,)])
        self.assertEqual(db.execute("SELECT seq,raw FROM events WHERE kind='payload'").fetchall(),
                         [(41, payload + bytes(2))])
        self.assertEqual(db.execute("SELECT DISTINCT kind FROM events ORDER BY kind").fetchall(),
                         [('io',), ('online',), ('open',), ('payload',)])
        self.assertFalse(select.select([port], [], [], 0)[0])

    def test_overflow_edges_extended_block_and_aggregated_foreign_frames(self):
        port, slave = self.stack.enter_context(virtual_port())
        worker = self.start("eles-collector", slave, "B", "--db", self.db)
        # Two hundred foreign packets must not hide a single alarm.
        os.write(port, passive_reply(0, b"\x01", to=0x23) * 200)
        for seq, mask in enumerate([1, 1, 3, 2, 0, 0]):
            raw = struct.pack("<5B12H", 1, 0, 0, 0xFF ^ (mask << 4), 0xFF, *range(12))
            send_fragments(port, passive_reply(seq, raw))
        totals = struct.pack("<3B4I", 0x80, 0, 0, 1, 2, 3, 4)
        extended = totals + bytes(range(6))
        send_fragments(port, passive_reply(7, totals))
        send_fragments(port, passive_reply(8, extended))
        with closing(sqlite3.connect(self.db)) as db:
            deadline = time.monotonic() + 3
            while db.execute("SELECT COUNT(*) FROM counters").fetchone()[0] < 2:
                self.assertLess(time.monotonic(), deadline)
                time.sleep(.02)
        self.finish(worker, terminate=True)
        db = self.read_db("passive", "B", slave)
        self.assertEqual(db.execute("SELECT foreign_frames FROM runs").fetchone(), (200,))
        self.assertEqual(db.execute("SELECT count(*) FROM events WHERE kind='address'").fetchone(), (1,))
        self.assertEqual(db.execute("SELECT raw FROM counters ORDER BY id").fetchall(),
                         [(totals,), (extended,)])
        self.assertEqual(db.execute("""SELECT seq FROM events WHERE kind='extended'""").fetchall(),
                         [(8,)])
        self.assertEqual(db.execute("""
            SELECT e.kind, e.seq, e.detail FROM events e
            JOIN samples s ON s.run_id=e.run_id AND s.seq=e.seq AND s.at_ms=e.at_ms
            WHERE e.kind IN ('overflow_on','overflow_off') ORDER BY e.id""").fetchall(), [
                ('overflow_on', 0, 'Перелив РЧВ 1000 м³'),
                ('overflow_on', 2, 'Перелив РЧВ 300 м³'),
                ('overflow_off', 3, 'Перелив РЧВ 1000 м³ снят'),
                ('overflow_off', 4, 'Перелив РЧВ 300 м³ снят'),
            ])


if __name__ == "__main__":
    unittest.main()
