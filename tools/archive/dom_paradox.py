"""Read-only decoder, restricted to the two DOM2000 Paradox 7 layouts.

Field types, order and width must match the shipped headers. Reference for
blocks and sortable numbers: pxlib 0.6.9 (fileformat.h, px_head.c, paradox.c).
No BDE, native driver, index rebuild or repair of damaged input.
"""
from dataclasses import dataclass
from datetime import date, datetime, timedelta
import math
import struct


def numbered(prefix, n):
    return tuple(f"{prefix}{i+1}" for i in range(n))


CHANNELS = numbered("R", 4) + ("Rsum",) + numbered("D", 16) + numbered("DD", 7)
MEASUREMENTS = ("Nzur", "Nkp", "Date", "Time") + CHANNELS
FILTER = ("NOMF", "VREMP", "VREMS", "RASHOD", "RASHODP", "TIP", "DATE")
SPECS = {
    MEASUREMENTS: ("measurements", bytes([9, 1, 6, 8, 2, 4, 20, 4] + [6, 8]*28)),
    FILTER: ("filters", bytes([6, 8]*6 + [2, 4])),
}
EPOCH = datetime(1899, 12, 30)
DAY_MS = 86_400_000


@dataclass(frozen=True)
class Header:
    kind: str
    names: tuple[str, ...]
    width: int
    count: int
    size: int
    block_size: int
    first: int
    last: int
    blocks: int


def header(data):
    if len(data) < 120:
        raise ValueError("Обрезан заголовок Paradox")
    width, size, table_type, block_kib, count, _, blocks, first, last = struct.unpack_from(
        "<HHBBIHHHH", data)
    n = struct.unpack_from("<H", data, 33)[0]
    if (table_type != 2 or data[57] != 12 or not 1 <= block_kib <= 32
            or n not in (7, 32) or not 120 <= size <= len(data)):
        raise ValueError("Неподдерживаемый тип таблицы Paradox")
    marker = struct.unpack_from("<I", data, 37)[0]
    if marker == 0xff00ff00:
        marker = struct.unpack_from("<I", data, 92)[0]
    if marker:
        raise ValueError("Поддерживаются только открытые таблицы")
    start = 120 + 2*n + 4*(n+1) + 261
    fields = data[start:size].split(b"\0", n)
    if len(fields) != n+1:
        raise ValueError("Обрезан список полей")
    names = tuple(field.decode("ascii") for field in fields[:n])
    if names not in SPECS:
        raise ValueError("Неизвестный состав полей DOM2000")
    kind, types = SPECS[names]
    if data[120:120+2*n] != types or sum(types[1::2]) != width:
        raise ValueError("Изменены типы или длины полей DOM2000")
    block_size = block_kib * 1024
    if len(data) != size + blocks*block_size:
        raise ValueError("Размер файла не совпадает с количеством блоков Paradox")
    if (not first or not last) and (count or first or last):
        raise ValueError("Несогласованные границы цепочки блоков")
    return Header(kind, names, width, count, size, block_size, first, last, blocks)


def records(data, h):
    """Follow the logical chain. Never recover deleted rows from slack space."""
    current, previous, seen, n = h.first, 0, set(), 0
    while current:
        if current > h.blocks or current in seen:
            raise ValueError(f"Недоступный или повторный блок {current}")
        seen.add(current)
        pos = h.size + (current-1)*h.block_size
        following, back, extra = struct.unpack_from("<HHh", data, pos)
        used = extra + h.width  # addDataSize excludes the first record
        if back != previous or not 0 <= used <= h.block_size-6 or used % h.width:
            raise ValueError(f"Повреждён заголовок блока {current}")
        for offset in range(pos+6, pos+6+used, h.width):
            n += 1
            if n > h.count:
                raise ValueError("Записей больше, чем указано в заголовке")
            yield n, offset, data[offset:offset+h.width]
        previous, current = current, following
    if previous != h.last or n != h.count:
        raise ValueError(f"Записи и цепочка блоков не согласованы с заголовком ({n}/{h.count})")


def number(bits):
    # The all-zero pattern means NULL. Numeric zero has its top bit set.
    if not bits:
        return None
    bits ^= 1 << 63 if bits >> 63 else (1 << 64)-1
    result, = struct.unpack(">d", bits.to_bytes(8, "big"))
    if not math.isfinite(result):
        raise ValueError("Неконечное число в строке Paradox")
    return result


def day(raw):
    return date.fromordinal(raw - (1 << 31)).isoformat() if raw else None


def clock(raw):
    if not raw:
        return None
    ms = raw - (1 << 31)
    if not 0 <= ms < DAY_MS:
        raise ValueError("Недопустимое время в строке Paradox")
    return (EPOCH + timedelta(milliseconds=ms)).time().isoformat(timespec="milliseconds")


def delphi_time(value):
    if not value:
        return None
    if not 0 < value < 2958466:
        raise ValueError("Недопустимая дата события промывки")
    return (EPOCH + timedelta(milliseconds=round(value * DAY_MS))).isoformat(timespec="milliseconds")


def measurement(row):
    nzur, object_bits, d, t, *data = struct.unpack(">BQII28Q", row)
    # BDE logical values false, true (1 or -1) and NULL.
    kind = {0: "unknown", 0x80: "hour", 0x81: "poll", 0x7f: "poll"}.get(nzur)
    if kind is None:
        raise ValueError(f"Неизвестное значение Nzur {nzur}")
    obj = number(object_bits)
    if obj is not None and (not obj.is_integer() or obj <= 0):
        raise ValueError(f"Неправильный номер объекта {obj}")
    return kind, obj, day(d), clock(t), tuple(map(number, data))


def filter_event(row):
    *fields, d = struct.unpack(">6QI", row)
    no, start, event, end_value, start_value, tip = map(number, fields)
    kind = {0: "start", 1: "end"}.get(tip, "unknown")
    return (no, kind, day(d), delphi_time(start), delphi_time(event),
            start_value, end_value, start, event, tip)
