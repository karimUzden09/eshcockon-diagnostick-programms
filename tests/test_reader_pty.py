"""Compare raw com_port_reader output with the real ELES emulator on private PTYs.

    # Build the bench-poll binaries as described in README.md.
    ELES_BIN_DIR=target/bench/debug READER_BIN=target/bench/debug/com_port_reader \
        python3 -B tests/test_reader_pty.py -v

The collector and emulator exchange bytes through two separate PTYs. Only
emulator replies are mirrored to the reader on a third openpty() pair.
"""
from contextlib import ExitStack
from pathlib import Path
import binascii
import json
import os
import re
import select
import signal
import subprocess
import sys
import tempfile
import time
import unittest
import zipfile

from test_collector_pty import BIN_DIR, ESCAPED, frame, send_fragments, virtual_port


READER = os.environ.get("READER_BIN")
POLLS = 5


@unittest.skipUnless(sys.platform in ("darwin", "linux"), "Requires POSIX pseudo-terminals")
@unittest.skipUnless(BIN_DIR and READER, "Set ELES_BIN_DIR and READER_BIN")
class ReaderPTY(unittest.TestCase):
    def setUp(self):
        self.stack = ExitStack()
        self.addCleanup(self.stack.close)
        self.folder = Path(self.stack.enter_context(tempfile.TemporaryDirectory())).resolve()

    def launch(self, program, *args):
        child = subprocess.Popen(
            [Path(program).resolve(), *args], cwd=self.folder, stdin=subprocess.DEVNULL,
            stdout=subprocess.DEVNULL, stderr=subprocess.PIPE)

        def cleanup():
            if child.poll() is None:
                child.kill()
            child.wait(timeout=3)
            child.stderr.close()

        self.stack.callback(cleanup)
        deadline = time.monotonic() + 5
        log = bytearray()
        while b"READY" not in log:
            timeout = max(0, deadline - time.monotonic())
            if not select.select([child.stderr], [], [], timeout)[0]:
                self.fail(f"{program} not ready. {log!r}")
            block = os.read(child.stderr.fileno(), 4096)
            if not block:
                self.fail(f"{program} stopped before READY. {log.decode(errors='replace')}")
            log.extend(block)
        return child

    def check_replies(self, wire, sequences, sensors):
        # Inspect a copy only. Neither this decoder nor the collector's
        # checksum validation can change what the reader is expected to save.
        prefix, *frames = wire.split(b"\xaa")
        self.assertEqual(prefix, b"")
        self.assertEqual(len(sequences), POLLS)
        self.assertEqual(len(frames), 2 * POLLS)
        for i, body in enumerate(frames):
            data = b"\xaa" + re.sub(rb"\x55([\x01-\x04])",
                                    lambda m: bytes([ESCAPED[m[1][0] - 1]]), body)
            self.assertEqual(data[1:4], bytes((0x12, 0x1A, sequences[i // 2])))
            self.assertEqual(data[5], 0x80 if i % 2 else 1)
            self.assertEqual(data[4], 19 if i % 2 else 13 + sensors * 2)
            self.assertEqual(len(data), data[4] + 7)
            valid = binascii.crc_hqx(data[:-2], 0) == int.from_bytes(data[-2:], "little")
            self.assertEqual(valid, i != 4, "Only the third readings block must have a bad CRC")
        self.assertIn(b"\x00\x00", wire)
        self.assertIn(b"\x55", wire, "The fixture must exercise escaped bytes")
        self.assertGreater(len(wire), 256)

    def test_raw_from_default_terminal(self):
        import termios as t

        # Unlike virtual_port(), this leaves canonical mode and echo on until
        # the reader applies its own defaults. The input includes Ctrl+C/XON.
        master, slave = os.openpty()
        self.stack.callback(os.close, master)
        self.stack.callback(os.close, slave)
        path = os.ttyname(slave)
        output = self.folder / "Проверка всех байтов.bin"
        output.write_bytes(b"keep")
        command = [READER, "--serial", path, "--f-path", output, "--quiet"]
        attempt = subprocess.run(command, capture_output=True, timeout=3)
        self.assertNotEqual(attempt.returncode, 0)
        self.assertIn(b"--overwrite", attempt.stderr)
        self.assertEqual(output.read_bytes(), b"keep")

        reader = self.launch(*command, "--overwrite")
        iflag, _, cflag, lflag, ispeed, ospeed, _ = t.tcgetattr(slave)
        if sys.platform == "darwin":
            self.assertEqual((ispeed, ospeed), (28800, 28800))
        self.assertEqual(cflag & t.CSIZE, t.CS8)
        self.assertTrue(cflag & t.CSTOPB)
        self.assertFalse(cflag & (t.PARENB | t.CRTSCTS))
        self.assertFalse(iflag & (t.IXON | t.IXOFF))
        self.assertFalse(lflag & (t.ECHO | t.ICANON))
        sent = bytes(range(256)) * 3 + bytes((0, 13, 10, 255, 0))
        self.assertEqual(os.write(master, sent), len(sent))
        deadline = time.monotonic() + 3
        while output.stat().st_size < len(sent):
            self.assertLess(time.monotonic(), deadline, "Incomplete binary data")
            time.sleep(0.01)
        self.assertEqual(output.read_bytes(), sent)
        self.assertFalse(select.select([master], [], [], 0.1)[0], "Reader echoed data")
        self.assertIsNone(reader.poll())

    def test_idle_timed_reader_reports_no_data(self):
        tap, path = self.stack.enter_context(virtual_port())
        archive = self.folder / "empty.zip"
        reader = self.launch(READER, "--serial", path, "--duration", "1", "--archive", archive)
        self.assertNotEqual(reader.wait(timeout=4), 0)
        self.assertIn("Нет принятых байтов", reader.stderr.read().decode())
        self.assertFalse(archive.exists())
        self.assertFalse(select.select([tap], [], [], 0)[0], "Reader transmitted while idle")

    def check_archive(self, tap, path, expected):
        # Replay only the emulator's bytes into the now-idle PTY. The analysis
        # must preserve the bad CRC as well as all zeroes and escaped bytes.
        archive = self.folder / "Проверка записи.zip"
        reader = self.launch(READER, "--serial", path, "--duration", "1", "--archive", archive)
        send_fragments(tap, expected)
        self.assertEqual(reader.wait(timeout=4), 0, reader.stderr.read())
        self.assertFalse(select.select([tap], [], [], 0)[0], "Reader transmitted during capture")
        with zipfile.ZipFile(archive) as z:
            self.assertEqual(z.read("raw/data.bin"), expected)
            settings = json.loads(z.read("settings.json"))
            self.assertEqual(settings["origin"], "serial")
            self.assertEqual(settings["port"], path)
            self.assertEqual((settings["baud"], settings["format"]), (28800, "8N2"))
            self.assertIsInstance(settings["started_unix_ms"], int)
            events = [json.loads(row) for row in z.read("events.jsonl").splitlines()]
            self.assertGreater(len(events), 1)
            self.assertTrue(all(e["direction"] == "unknown" for e in events))
            times = [e["at_us"] for e in events]
            self.assertTrue(all(isinstance(t, int) and t >= 0 for t in times))
            self.assertEqual(times, sorted(times))
            self.assertEqual(sum(e["length"] for e in events), len(expected))
            summary = z.read("summary.txt").strip()
            lines = summary.splitlines()
            self.assertIn(b"TX: 0", lines)
            self.assertIn(f"RX: {POLLS * 2 - 1}".encode(), lines)
            self.assertIn(b"CRC: 1", lines)
        result = subprocess.run([READER, "--analyze", archive], timeout=4,
                                capture_output=True, check=True)
        self.assertEqual(result.stdout.strip(), summary)

    def capture(self, profile, sensors):
        client, collector_path = self.stack.enter_context(virtual_port())
        server, emulator_path = self.stack.enter_context(virtual_port())
        tap, reader_path = self.stack.enter_context(virtual_port())
        output = self.folder / f"Ответы {profile}.bin"
        reader = self.launch(READER, "--serial", reader_path, "--f-path", output)
        emulator = self.launch(Path(BIN_DIR) / "eles-emulator", "--port", emulator_path,
                               "--profile", profile, "--fault-every", "3")
        collector = self.launch(Path(BIN_DIR) / "eles-collector", "--port", collector_path,
                                "--profile", profile, "--poll", "--count", str(POLLS),
                                "--interval-ms", "450", "--timeout-ms", "300",
                                "--db", self.folder / "collector.sqlite")
        expected = bytearray()
        sequences = []
        deadline = time.monotonic() + 10
        while collector.poll() is None:
            self.assertLess(time.monotonic(), deadline, "Polling did not finish")
            ready = select.select([client, server, tap], [], [], 0.05)[0]
            self.assertNotIn(tap, ready, "Reader transmitted bytes")
            if client in ready:
                request, wire = frame(client)
                self.assertEqual(request[1:3], b"\x1a\x12")
                self.assertIn(request[5], (0, 1))
                self.assertEqual(request[6:-2], bytes((0, 0, 3, sensors)))
                if request[5] == 1:
                    sequences.append(request[3])
                send_fragments(server, wire)
            if server in ready:
                reply = os.read(server, 512)
                self.assertTrue(reply)
                expected.extend(reply)
                self.assertEqual(os.write(client, reply), len(reply))
                if len(reply) >= 3:
                    send_fragments(tap, reply)
                else:
                    self.assertEqual(os.write(tap, reply), len(reply))

        self.assertEqual(collector.returncode, 0, collector.stderr.read())
        emulator.terminate()
        self.assertEqual(emulator.wait(timeout=3), 0, emulator.stderr.read())
        self.check_replies(expected, sequences, sensors)
        # The file must contain the full stream before termination, including
        # the last short read. Shutdown must neither flush stale data nor pad.
        deadline = time.monotonic() + 3
        while not output.exists() or output.stat().st_size < len(expected):
            self.assertLess(time.monotonic(), deadline, "Capture was not flushed")
            time.sleep(0.02)
        self.assertIsNone(reader.poll(), "Reader stopped before SIGTERM")
        self.assertEqual(output.read_bytes(), expected)
        self.assertFalse(select.select([tap], [], [], 0.1)[0], "Reader transmitted while idle")
        reader.terminate()
        self.assertIn(reader.wait(timeout=3), (0, -signal.SIGTERM), reader.stderr.read())
        self.assertEqual(output.read_bytes(), expected)
        self.assertFalse(select.select([tap], [], [], 0)[0], "Reader transmitted on exit")
        self.check_archive(tap, reader_path, expected)
        if directory := os.environ.get("READER_DEMO_DIR"):
            data = output.read_bytes()
            with (Path(directory) / f"emulator-{profile}.bin").open("xb") as dest:
                dest.write(data)
            print(f"\n{profile} — {2 * POLLS} кадров, {len(data)} байт, нулей {data.count(0)}. "
                  "Все байты совпали.", flush=True)

    def test_profile_a(self):
        self.capture("A", 9)

    def test_profile_b(self):
        self.capture("B", 8)


if __name__ == "__main__":
    unittest.main()
