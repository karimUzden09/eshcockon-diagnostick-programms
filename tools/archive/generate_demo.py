"""Generate an isolated, synthetic, minute-resolution Eshkakon archive.

All intervals are half-open. Times are local to the demo clock. Nothing in
this module reads installation data or the imported DOM2000 archive.
"""
import argparse
from contextlib import closing
from math import cos, pi, sin, tau
import os
from pathlib import Path
import sqlite3
from tempfile import TemporaryDirectory

OUTPUT = Path(__file__).resolve().parents[2] / "data" / "demo-30d.sqlite"
DAY = 24 * 60
DAYS = 30
START = "2025-06-01"
APP_ID = int.from_bytes(b"ESDM", "big")
VERSION = 1

# In the same order as eshkakon_telemetry::CHANNELS, including the four sections.
CHANNELS = (
    "a_d1", "b_d3", "a_d2", "a_d4", "a_d7", "a_d8", "a_d5", "a_d6",
    "b_d6", "b_d5", "b_d7", "b_d8", "b_d9",
    "a_r1", "a_r2", "a_r3", "a_r4", "b_r1", "b_r2", "b_r3", "b_r4",
)
FIELDS = ",\n    ".join(
    f"{c} REAL CHECK (({c} IS NOT NULL) = online_{c[0]})" for c in CHANNELS
)
SCHEMA = f"""
PRAGMA application_id={APP_ID};
PRAGMA user_version={VERSION};
CREATE TABLE meta (key TEXT PRIMARY KEY, value TEXT NOT NULL);
CREATE TABLE samples (
    minute INTEGER PRIMARY KEY CHECK(minute BETWEEN 0 AND {DAY * DAYS - 1}),
    online_a INTEGER NOT NULL CHECK(online_a IN (0,1)),
    online_b INTEGER NOT NULL CHECK(online_b IN (0,1)),
    turbid INTEGER NOT NULL CHECK(turbid IN (0,1) AND turbid <= online_b),
    washing INTEGER CHECK(washing BETWEEN 1 AND 12),
    standby INTEGER CHECK(standby BETWEEN 1 AND 12),
    {FIELDS},
    CHECK ((washing IS NOT NULL) + (standby IS NOT NULL) <= online_a)
);
CREATE TABLE washes (
    start_minute INTEGER PRIMARY KEY REFERENCES samples(minute),
    end_minute INTEGER NOT NULL CHECK(end_minute > start_minute),
    filter_no INTEGER NOT NULL CHECK(filter_no BETWEEN 1 AND 12),
    volume_m3 REAL NOT NULL CHECK(volume_m3 > 0)
);
CREATE TABLE events (
    minute INTEGER PRIMARY KEY REFERENCES samples(minute),
    kind TEXT NOT NULL CHECK(kind IN ('wash','loss','restored','warning')),
    filter_no INTEGER CHECK(filter_no BETWEEN 1 AND 12),
    message TEXT NOT NULL,
    CHECK ((kind='wash') = (filter_no IS NOT NULL))
);
CREATE VIEW timeline AS
SELECT strftime('%Y-%m-%dT%H:%M:%S', '{START}', '+' || minute || ' minutes') AS recorded_at,
       samples.*
FROM samples;
"""


def schedule(day):
    """Use global minute indexes, with day numbered from 1 through 30."""
    base = (day - 1) * DAY
    cycles = []
    for slot in range(12):
        # Rotate the filters each day while keeping approximately two-hour spacing.
        no = (slot + 3 + (day - 15) * 5) % 12 + 1
        jitter = (day * 7 + slot * 11) % 18
        duration = 5 + (day * 3 + slot * 5) % 8
        if day == 15 and slot == 5:
            jitter, duration = 0, 8
        if day == 15 and slot == 7:
            jitter, duration = 2, 8
        if day == 15 and slot == 8:
            jitter = 32
        start = base + 120 * slot + jitter
        cycles.append((start, start + duration, no))

    def window(start, duration):
        return range(base + start, base + start + duration)

    if day == 15:
        return cycles, window(670, 15), window(855, 15), window(960, 30)
    a = window(60 + 120 * ((day * 5) % 6) + day % 8, 7 + day % 12)
    b = window(780 + 120 * ((day * 7) % 6) + day % 11, 6 + day % 13)
    peak = window(932 + day % 5, 18 + day % 6)
    return cycles, a, b, peak


def pulse(position, duration, ramp):
    """Smooth rise and fall over a finite interval."""
    if not 0 <= position < duration:
        return 0.
    edge = min(position + 1, duration - position, ramp)
    return (1 - cos(edge * pi / ramp)) / 2


def readings(minute, wash_strength, turbidity):
    """Illustrative curves with daily, weekly and local variations."""
    day = minute // DAY + 1
    local = minute % DAY
    phase = tau * minute / DAY
    week = sin(phase / 7)
    demand = (-0.62*cos(phase) - 0.39*cos(2*phase - 1.15)
              + 0.09*week + 0.04*sin(phase * 9.2))
    reservoir = 1211.96 + 0.128*sin(phase / 23) + 0.027*week - 0.022*demand
    sections = [round(2.71 + 0.11*n + 0.12*sin(phase*3.1 + n)
                      + 0.06*sin(phase*15.3 + n/2) - 0.05*demand, 1)
                for n in range(1, 5)]
    # The bypass and seasonal line only operate during selected daytime windows.
    bypass = pulse(local - 520, 65, 8) if day in (4, 9, 15, 21, 26, 29) else 0
    seasonal = pulse(local - 765, 70, 9) if day % 3 == 0 else 0
    return (
        round(3.24 + 0.1*sin(phase*3) - 0.04*wash_strength + 0.02*week, 2),
        round(reservoir, 2),
        round(3.125 - 0.185*demand + 0.058*sin(phase*4.1), 3),
        round(2.10 + 0.14*cos(phase+0.6) + 0.052*sin(phase*7.9), 2),
        *sections,
        round(6.6 - 0.37*cos(phase-1.6) + 0.47*week + 0.03*day, 1),
        round(15.7 - 5.2*cos(phase-0.8) + 2.2*week + 0.35*sin(phase*6.4), 1),
        round(0.077 + 0.014*sin(phase*13.4) + 0.01*week + 2.38*turbidity, 2),
        round(0.031 + 0.007*sin(phase*8.6) + 0.004*week + 0.79*turbidity, 2),
        round(0.26 + 0.016*sin(phase*7.9) - 0.016*demand + 0.012*turbidity, 2),
        round(1588 + 116*demand + 13*sin(phase*19) - 80*bypass),
        round(1609 + 104*demand + 16*sin(phase*15.4) - 90*bypass),
        round((224 + 7*sin(phase*79) + 4*week)*wash_strength),
        round((170 + 5*sin(phase*12))*bypass),
        round(1080 + 92*demand + 12*sin(phase*17.4)),
        round(2074 + 128*demand + 19*sin(phase*12.7) - 112*seasonal),
        round((4.3 + 0.75*cos(phase*63))*wash_strength),
        round((112 + 5*cos(phase*11))*seasonal),
    )


def populate_day(db, day):
    cycles, loss_a, loss_b, peak = schedule(day)
    active, standby, events = {}, {}, []
    for start, end, no in cycles:
        for t in range(start, end):
            active[t] = (no, pulse(t - start, end - start, 2))
        for t in range(end, end + 3):
            standby[t] = no
        events.extend([
            (start, "wash", no, f"Фильтр №{no} · началась промывка"),
            (end, "wash", no, f"Фильтр №{no} · завершена промывка"),
        ])
    for src, loss in (("A", loss_a), ("B", loss_b)):
        events.extend([
            (loss.start, "loss", None, f"Источник {src} недоступен"),
            (loss.stop, "restored", None, f"Связь с источником {src} восстановлена"),
        ])
    events.extend([
        (peak.start, "warning", None, "Повышенная мутность воды"),
        (peak.stop, "restored", None, "Мутность вернулась к обычному уровню"),
    ])

    def samples():
        for t in range((day-1)*DAY, day*DAY):
            online = {"a": t not in loss_a, "b": t not in loss_b}
            no, strength = active.get(t, (None, 0))
            turbidity = pulse(t - peak.start, len(peak), 7)
            values = readings(t, strength, turbidity)
            yield (t, online["a"], online["b"], t in peak, no, standby.get(t),
                   *(v if online[c[0]] else None for c, v in zip(CHANNELS, values, strict=True)))

    params = ",".join("?" for _ in range(6 + len(CHANNELS)))
    db.executemany(f"INSERT INTO samples VALUES ({params})", samples())
    # One-minute rectangular integration of A·R3 alone, up to but excluding end.
    db.executemany("""INSERT INTO washes
        SELECT ?1, ?2, ?3, SUM(a_r3) / 60.0 FROM samples
        WHERE minute >= ?1 AND minute < ?2""", cycles)
    db.executemany("INSERT INTO events VALUES (?,?,?,?)", events)


def generate(output=OUTPUT):
    """Publish a complete file exclusively, never truncate an existing path."""
    output = Path(output)
    if output.exists() or output.is_symlink():
        raise FileExistsError(f"Файл уже существует. Выберите другой --output ({output})")
    output.parent.mkdir(exist_ok=True, parents=True)
    with TemporaryDirectory(dir=output.parent) as tmp:
        path = Path(tmp) / "new.sqlite"
        with closing(sqlite3.connect(path)) as db, db:
            db.execute("PRAGMA foreign_keys=ON")
            db.executescript(SCHEMA)
            db.executemany("INSERT INTO meta VALUES (?,?)", [
                ("kind", "eshkakon-demo"), ("start", START), ("minutes", str(DAY * DAYS)),
                ("step_seconds", "60"), ("description", "Синтетические данные для демонстрации"),
            ])
            for day in range(1, DAYS + 1):
                populate_day(db, day)
            if db.execute("PRAGMA integrity_check").fetchall() != [("ok",)]:
                raise ValueError("Нарушена целостность архива")
        # A concurrent creator must not lose their file, even after the initial check.
        os.link(path, output)


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description="Синтетический архив Эшкакона за июнь 2025 года")
    parser.add_argument("--output", type=Path, default=OUTPUT, help="Путь для новой базы SQLite")
    args = parser.parse_args()
    try:
        generate(args.output)
    except (OSError, sqlite3.Error, ValueError) as err:
        parser.exit(1, f"Ошибка создания архива. {err}\n")
    print(args.output.resolve())
