"""Extract the Eshkakon cache in a saved DOM2000 configuration.

The shared time_p marks processing in Unit7.vivodKR. It is not a timestamp
for every value and does not identify the periods of the cached differences.
These tables deliberately have no foreign key to archived observations.
"""
from datetime import datetime, timedelta
from math import isfinite
import sqlite3
import struct

# Byte offsets in the two supported Delphi records. Other sizes are rejected.
LAYOUTS = {
    231768: dict(k1=0, k2=8580, k1r=19308, k2r=27888, time_p=55792,
                 naim=58011, kolDN=66620, kolKP00=86962, ks=114360,
                 ksR=159405, kolR=204456),
    98072: dict(k1=0, k2=2244, k1r=5052, k2r=7296, time_p=14608,
                naim=15211, kolDN=18908, kolKP00=29266, ks=47320,
                ksR=59101, kolR=70888),
}


SQL = """
CREATE TABLE IF NOT EXISTS pri_snapshots (
    file_id INTEGER PRIMARY KEY REFERENCES files(id) ON DELETE CASCADE,
    layout_bytes INTEGER NOT NULL,
    confidence TEXT NOT NULL,
    status TEXT NOT NULL CHECK (status IN ('state', 'empty')),
    object_no INTEGER,
    object_name TEXT,
    time_p TEXT,
    time_offset INTEGER NOT NULL,
    time_raw BLOB NOT NULL,
    d_count INTEGER NOT NULL,
    r_count INTEGER NOT NULL
);
CREATE TABLE IF NOT EXISTS pri_values (
    file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    channel TEXT NOT NULL,
    label TEXT NOT NULL,
    metric TEXT NOT NULL CHECK (metric IN ('da','sumr0','sumrCP','sumrP','sumrMP')),
    configured INTEGER NOT NULL CHECK (configured IN (0,1)),
    quality TEXT NOT NULL,
    raw_value NUMERIC,
    byte_offset INTEGER NOT NULL,
    raw_bytes BLOB NOT NULL,
    k1 REAL,
    k2 REAL,
    estimated_m3 REAL,
    formula TEXT,
    PRIMARY KEY (file_id, channel, metric)
);
CREATE TABLE IF NOT EXISTS pri_filters (
    file_id INTEGER NOT NULL REFERENCES files(id) ON DELETE CASCADE,
    filter_no INTEGER NOT NULL CHECK (filter_no BETWEEN 1 AND 12),
    started_at TEXT NOT NULL,
    start_offset INTEGER NOT NULL,
    start_raw BLOB NOT NULL,
    counter_at_start REAL,
    counter_offset INTEGER NOT NULL,
    counter_raw BLOB NOT NULL,
    last_change_at TEXT,
    change_offset INTEGER NOT NULL,
    change_raw BLOB NOT NULL,
    quality TEXT NOT NULL,
    PRIMARY KEY (file_id, filter_no)
);
"""

# Array bases, excluding the row index. Unit4.dtd_T with Delphi alignment for
# A/SRC. In B/B2 the row counts differ between arrays. The offsets below are
# inferred from the layout and corroborated by the two builds' field accesses.
BASES = {
    231768: dict(da=106040, sumr0=66916, sumrCP=86968, sumrP=91128,
                 sumrMP=89048, filterV=73424, RashodPred=231380, RashodPredVR=231512),
    98072: dict(da=39000, sumr0=19076, sumrCP=29272, sumrP=31384,
                sumrMP=30328, filterV=22384, RashodPred=97684, RashodPredVR=97816),
}
OBJECT = 2
PERIODS = ('sumrCP', 'sumrP', 'sumrMP')


def short_string(data, pos, capacity):
    length = data[pos]
    if length > capacity or pos + capacity >= len(data):
        raise ValueError(f'Bad ShortString at {pos}')
    value = data[pos+1:pos+length+1].decode('cp1251')
    if not value.isprintable():
        raise ValueError(f'Bad label at {pos}')
    return value


def _number(data, offset, fmt):
    """Keep the original little-endian bytes even for a non-finite Single."""
    fmt = '<' + fmt
    raw = data[offset:offset + struct.calcsize(fmt)]
    value, = struct.unpack(fmt, raw)
    return (value if isfinite(value) else None), offset, raw


def _timestamp(data, offset):
    days, _, raw = _number(data, offset, 'd')
    # TDateTime zero is unset. A time without a date cannot date a wash.
    if days is None or days < 1:
        return None, offset, raw
    try:
        when = datetime(1899, 12, 30) + timedelta(days=days)
    except OverflowError:
        return None, offset, raw
    return when.isoformat(timespec='milliseconds'), offset, raw


def _values(data, layout, bases, d_count, r_count):
    # Unit7.vivUE stores already converted analog values. OtladU.SumRashod
    # stores unsigned counters. Unit11.Rashod0/1/2 store differences as Int64.
    for kind, slots, count, label_key, suffix in (
        ('D', 9, d_count, 'ks', ''), ('R', 4, r_count, 'ksR', 'r')
    ):
        for i in range(slots):
            index = OBJECT * 33 + i
            label = short_string(data, layout[label_key] + 21 * index, 20)
            k1 = _number(data, layout['k1' + suffix] + 4 * index, 'f')[0]
            k2 = _number(data, layout['k2' + suffix] + 4 * index, 'f')[0]
            configured = i < count
            for metric in (('da',) if kind == 'D' else ('sumr0', *PERIODS)):
                if metric == 'da':
                    offset = bases[metric] + 4 * (OBJECT * 32 + i)
                    field = _number(data, offset, 'f')
                else:
                    fmt = 'I' if metric == 'sumr0' else 'q'
                    offset = bases[metric] + struct.calcsize('<' + fmt) * (OBJECT * 4 + i)
                    field = _number(data, offset, fmt)
                value = field[0]
                flags = []
                if not configured:
                    flags.append('outside_count')
                if value is None:
                    flags.append('nonfinite')
                if k1 is None or k2 is None:
                    flags.append('nonfinite_coefficient')
                elif k2 == 0:
                    flags.append('zero_divisor')
                elif k1 <= 0 or k2 < 0:
                    flags.append('invalid_scale')
                if not label:
                    flags.append('unlabelled')
                if metric in PERIODS and not 0 <= value <= 0xffffffff:
                    # The temporary variable t in Unit11 is a LongWord.
                    flags.append('outside_longword')

                estimate = formula = None
                if metric in PERIODS and not flags:
                    estimate = value * k1 / (k2 * 3600)
                    formula = 'Unit11: delta*k1r/(k2r*3600), unverified'
                yield (f'{kind}{i+1}', label, metric, configured,
                       ','.join(flags) or 'unverified', *field, k1, k2, estimate, formula)


def _filters(data, bases):
    # FilterEskakon.RsF remembers the start counter as Single, which may have
    # lost precision. Unit4.FilterE updates filterV on either edge. A later
    # edge alone cannot supply an end counter or prove a completed cycle.
    for f in range(1, 13):
        start = _timestamp(data, bases['RashodPredVR'] + 8 * f)
        if start[0] is None:
            continue
        counter = _number(data, bases['RashodPred'] + 4 * f, 'f')
        change = _timestamp(data, bases['filterV'] + 8 * (OBJECT * 16 + f))
        flags = []
        if counter[0] is None:
            flags.append('nonfinite_counter')
        if change[0] is None:
            flags.append('missing_change')
        elif change[0] < start[0]:
            flags.append('change_before_start')
        yield (f, *start, *counter, *change, ','.join(flags) or 'unverified')


def insert_state(db: sqlite3.Connection, file_id: int, data: bytes) -> None:
    """Insert a single file in the caller's transaction, after SQL was applied."""
    size = len(data)
    if size not in BASES:
        raise ValueError(f'Unsupported DOM2000 PRI size: {size}')
    layout, bases = LAYOUTS[size], BASES[size]
    obj_index = OBJECT - 1
    name = short_string(data, layout['naim'] + 31 * obj_index, 30)
    objects, = struct.unpack_from('<H', data, layout['kolKP00'])
    d_count, = struct.unpack_from('<i', data, layout['kolDN'] + 4 * obj_index)
    r_count, = struct.unpack_from('<i', data, layout['kolR'] + 4 * obj_index)
    time_p = _timestamp(data, layout['time_p'])
    # 1Dom2000.pri has no object, no cache time and no channel configuration.
    empty = not (objects or name or d_count or r_count or any(time_p[2]))
    if not empty and not (name == 'Эшкакон' and OBJECT <= objects <= (32 if size == 231768 else 16)
                          and 0 <= d_count <= 9 and 0 <= r_count <= 4):
        raise ValueError('Unrecognised Eshkakon PRI configuration')
    confidence = 'source_layout' if size == 231768 else 'inferred_layout'
    db.execute(
        'INSERT INTO pri_snapshots VALUES (?,?,?,?,?,?,?,?,?,?,?)',
        (file_id, size, confidence, 'empty' if empty else 'state',
         None if empty else OBJECT, name or None, *time_p, d_count, r_count))
    if empty:
        return
    db.executemany('INSERT INTO pri_values VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?)',
                   ((file_id, *row) for row in _values(data, layout, bases, d_count, r_count)))
    db.executemany('INSERT INTO pri_filters VALUES (?,?,?,?,?,?,?,?,?,?,?,?)',
                   ((file_id, *row) for row in _filters(data, bases)))
