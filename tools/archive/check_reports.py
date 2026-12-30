"""Independently verify Rust reports and replay frames against the synthetic SQLite.

Run from the workspace root with Python 3.10+ and SQLite 3.25+:
cargo run --release --locked -p eshkakon-model --example audit | python3 tools/archive/check_reports.py
Append --markdown to replace docs/report-audit.md only after a successful check.
"""
import argparse
from bisect import bisect_left
import csv
from collections import Counter
from contextlib import closing
from decimal import Decimal, ROUND_HALF_UP
from functools import lru_cache
from math import isclose, isfinite, sqrt, tan, trunc
from pathlib import Path
import sqlite3
import struct
import sys

ROOT = Path(__file__).resolve().parents[2]
DEMO = ROOT / "data/demo-30d.sqlite"
DAY = 1440
MONTH = 30 * DAY
# The model contains 21 channels. A report preserves gaps in the original PRI
# positions and B·D9 is outside its configured eight sensors.
PRECISION = {"A": [2, 3, None, 2, 1, 1, 1, 1, None],
             "B": [None, None, 2, None, 1, 1, 2, 2]}
CHANNELS = ("a_d1 b_d3 a_d2 a_d4 a_d7 a_d8 a_d5 a_d6 "
            "b_d6 b_d5 b_d7 b_d8 b_d9 a_r1 a_r2 a_r3 a_r4 b_r1 b_r2 b_r3 b_r4").split()
TOLERANCE = 1e-7


def same(actual, expected):
    if expected is None:
        return actual == ""
    if isinstance(expected, str):
        return actual == expected
    if isinstance(expected, tuple):
        digits, expected = expected
        prefix, _, actual = actual.partition(":")
        if prefix != str(digits):
            return False
    try:
        return isclose(float(actual), expected, abs_tol=TOLERANCE, rel_tol=0)
    except ValueError:
        return False


class Dump:
    """Compare the stream in order, including empty cells, row links and precision."""
    def __init__(self, source):
        self.lines = iter(source)
        self.count = 0
        self.sheets = Counter()
        self.rows = Counter()
        self.rounding = {"A": [], "B": []}

    def compare(self, context, expected):
        self.count += 1
        line = next(self.lines, None)
        if line is None:
            raise ValueError(f"{context}: выгрузка оборвалась на строке {self.count}")
        fields = line.rstrip("\r\n").split("\t")
        if len(fields) != len(expected):
            raise ValueError(f"{context}: получено {len(fields)} полей, ожидалось {len(expected)}")
        for i, (actual, value) in enumerate(zip(fields, expected)):
            if not same(actual, value):
                raise ValueError(f"{context}, строка {self.count}, поле {i + 1}: "
                                 f"получено {actual!r}, ожидалось {value!r}")

    def sheet(self, db, kind, src, start, end, rows):
        missing, = db.execute(f"SELECT sum(1-online_{src}) FROM samples "
                              "WHERE minute>=? AND minute<?", (start, end)).fetchone()
        name = f"{kind} {src} [{start}, {end})"
        width = len(rows[0][1])
        jumps = sum(t is not None for t, _, _ in rows)
        self.compare(name, ["Sheet", kind, src, start, end, missing, width, len(rows), jumps])
        self.sheets[kind] += 1
        self.rows[kind] += len(rows)
        for i, (t, values, precision) in enumerate(rows):
            fields = [t]
            for value, digits in zip(values, precision, strict=True):
                if value is None:
                    fields.append(None)
                elif isinstance(value, str):
                    fields.append(f"t:{value}")
                else:
                    # Precision is part of the numeric cell, even for zero.
                    fields.append((digits, value))
            self.compare(f"{name}, запись {i + 1}", fields)

    def finish(self):
        if next(self.lines, None) is not None:
            raise ValueError(f"Лишние данные после строки {self.count}")


def legacy(level, hw, profile):
    """Port of Unit7:37–73, with the final segment index observed in A or B.
    Return integer m³ like trunc at Unit7:243. No x87 bit-exactness assumed.
    """
    if not isfinite(level) or profile not in ('A', 'B'):
        raise ValueError('Bad level or unknown profile')
    h, w = hw
    level = min(level, h[-1])
    i = bisect_left(h, level)
    if i == 0:
        return 0
    if i == 1:
        return None
    total = sum((w[k-1]+w[k]) * (h[k]-h[k-1]) / 2 for k in range(1, i))
    j = i-1 if profile == 'A' else i
    temp = (sqrt(w[j])-sqrt(w[j-1])) / 2
    temp = tan((h[j]-h[j-1]) / temp)
    temp = (level-h[j-1]) / temp
    temp *= 2
    temp = (sqrt(w[j-1])+temp)**2
    total += (w[j-1]+temp) * (level-h[j-1]) / 2
    return trunc(max(total, 0))


def reservoir():
    # Elevation and surface area at the reference nodes, in m and m².
    hw = (
        (1166.3, 1167., 1168., 1169., 1170., 1175., 1180., 1185., 1190., 1195.,
         1200., 1205., 1210., 1212.),
        (0., 34700., 37000., 39500., 42100., 53100., 91500., 124200., 161000.,
         212000., 273000., 334000., 394000., 419000.),
    )
    table = {}
    with (ROOT / "crates/telemetry/reference/volume.csv").open(encoding="utf-8", newline="") as f:
        for dm, row in zip(range(11700, 12131), csv.DictReader(f), strict=True):
            if Decimal(row["level_m"]) * 10 != dm:
                raise ValueError(f"Пропущена отметка {dm} дм")
            table[dm] = int(row["doc2017_m3"])

    @lru_cache(maxsize=None)
    def estimates(level):
        if level is None:
            return None, None, None
        dm = Decimal(str(level)) * 10
        left = int(dm)
        fraction = dm - left
        interpolated = table[left]
        if fraction:
            interpolated += fraction * (table[left + 1] - table[left])
        return legacy(level, hw, "A"), legacy(level, hw, "B"), float(interpolated)

    return estimates


def verify_frames(db, dump):
    # Compute independent prefix sums of rates in SQL, dividing once per interval.
    # Excluding CURRENT ROW checks period starts, the first gap and recovery.
    windows = {"h": "minute/60", "d": "minute/1440", "m": "0"}
    fields = []
    for src in "ab":
        fields.extend(f"coalesce(sum(1-online_{src}) OVER {w},0)>0" for w in windows)
        for n in range(1, 5):
            fields.extend(f"coalesce(sum({src}_r{n}) OVER {w},0)/60.0" for w in windows)
    clauses = [f"{w} AS (PARTITION BY {group} ORDER BY minute "
               "ROWS BETWEEN UNBOUNDED PRECEDING AND 1 PRECEDING)"
               for w, group in windows.items()]
    rows = db.execute(f"""
        SELECT minute,online_a,online_b,turbid,washing,standby,{','.join(CHANNELS)},
               {','.join(fields)}
        FROM samples WINDOW {','.join(clauses)} ORDER BY minute
    """)
    estimates = reservoir()
    elapsed = volume = 0
    for t, row in zip(range(MONTH), rows, strict=True):
        minute, a, b, turbid, washing, standby = row[:6]
        values = row[6:6 + len(CHANNELS)]
        if minute != t or any((value is not None) != bool(a if key[0] == "a" else b)
                              for key, value in zip(CHANNELS, values)):
            raise ValueError(f"SQLite, минута {t}: нарушена последовательность или доступность")
        if washing is None:
            elapsed = volume = 0
        dump.compare(f"Кадр {t}", ["Frame", t, t % DAY * 60, a, b, turbid, washing, standby,
                                   elapsed, volume / 60, *values, *estimates(values[1]),
                                   *row[6 + len(CHANNELS):]])
        if washing is not None:
            elapsed += 60
            volume += values[CHANNELS.index("a_r3")]


def hhmm(t):
    return f"{t % DAY // 60:02}:{t % 60:02}"


def dom_totals(hours):
    # Python round uses nearest-even. Model Single storage BEFORE adding R1+R2.
    screen = [0] * 5
    printed = [0.] * 5
    for _, row, _ in hours:
        if row[1] is None:
            continue
        q = struct.unpack("<4f", struct.pack("<4f", *row[1:5]))
        for i, value in enumerate((*q, q[0] + q[1])):
            screen[i] = round(screen[i] + value)
            printed[i] += value
    # QuickReport's exact tie rule is unknown. The demo assumes halves away from zero.
    return screen, [int(Decimal(v).to_integral_value(rounding=ROUND_HALF_UP)) for v in printed]


def measurements(db, dump, kind, src, start, end):
    digits = PRECISION[src]
    rates = [f"{src}_r{n}" for n in range(1, 5)] + [f"{src}_r1+{src}_r2"]
    sensors = [f"{src}_d{i}" if d is not None else "NULL" for i, d in enumerate(digits, 1)]
    full = kind == "Full"
    if full:
        columns = [*rates, f"1-online_{src}", *sensors]
    else:
        columns = [*(f"sum({x})/60.0" for x in rates), f"sum(1-online_{src})",
                   *(f"avg({x})" for x in sensors)]
    precision = [None, *([0 if full else 2] * 5), 0,
                 *(d if full or d is None else max(d, 2) for d in digits)]
    query = (f"SELECT {'minute' if full else 'min(minute)'},{','.join(columns)} "
             "FROM samples WHERE minute>=? AND minute<?")
    group = {"Daily": "GROUP BY minute/60", "Full": ""}.get(kind, "GROUP BY minute/1440")
    rows = []
    for t, *data in db.execute(f"{query} {group} ORDER BY 1", (start, end)):
        if full:
            label = hhmm(t)
        elif kind == "Daily":
            label = f"{t % DAY // 60 + 1:02}:00"
        else:
            label = f"{t // DAY + 1:02}.06"
        rows.append((t, [label, *data], precision))
    if not full:
        total = db.execute(query, (start, end)).fetchone()[1:]
        if kind == "Daily":
            screen, printed = dom_totals(rows)
            dump.rounding[src].append((total[4], screen[4], printed[4]))
        rows.append((None, ["Итого", *total], precision))
        if kind == "Daily":
            for name, rounded in (("DOM2000", screen), ("Печать", printed)):
                rows.append((None, [name, *rounded, *([None] * (1 + len(digits)))],
                             [0] * len(precision)))
    dump.sheet(db, kind, src, start, end, rows)


def verify_washes(db, dump):
    # Reconstruct each contiguous run from minute samples, independently of washes.
    cycles = db.execute("""
        WITH active AS (
            SELECT minute, washing, a_r3,
                   minute-row_number() OVER (PARTITION BY washing ORDER BY minute) AS run
            FROM samples WHERE washing IS NOT NULL
        )
        SELECT min(minute),max(minute)+1,washing,sum(a_r3)/60.0
        FROM active GROUP BY washing,run ORDER BY 1
    """).fetchall()
    if len(cycles) != 360 or cycles != db.execute(
            "SELECT start_minute,end_minute,filter_no,volume_m3 FROM washes ORDER BY 1").fetchall():
        raise ValueError("Таблица washes расходится с минутными показаниями A·R3")
    events = []
    for start, end, n, volume in cycles:
        elapsed = end - start
        events.extend([(start, [n, "Промывка", hhmm(start), None, None, None], [0] * 6),
                       (end, [n, "Снято", None, hhmm(end), volume, f"{hhmm(elapsed)}:00"],
                        [0, None, None, None, 6, None])])
    if [(t, r[0]) for t, r, _ in events] != db.execute(
            "SELECT minute,filter_no FROM events WHERE kind='wash' ORDER BY minute").fetchall():
        raise ValueError("Границы промывок не совпадают с событиями")
    for start in range(0, MONTH, DAY):
        rows = [r for r in events if start <= r[0] < start + DAY]
        dump.sheet(db, "Filters", "A", start, start + DAY, rows)
    stats = db.execute("""
        SELECT min(start_minute), filter_no, count(*),sum(end_minute-start_minute),
               sum(volume_m3),avg(volume_m3),max(volume_m3)
        FROM washes GROUP BY filter_no ORDER BY filter_no
    """).fetchall()
    totals = db.execute("""
        SELECT count(*),sum(end_minute-start_minute),sum(volume_m3),avg(volume_m3),max(volume_m3)
        FROM washes
    """).fetchone()
    precision = [0, 0, 0, 2, 2, 2]
    rows = [(t, values, precision) for t, *values in stats]
    rows.append((None, ["Итого", *totals], precision))
    dump.sheet(db, "WashStats", "A", 0, MONTH, rows)
    return totals


def verify(db, dump):
    verify_frames(db, dump)
    for src in "AB":
        for t in range(0, MONTH, DAY):
            for kind in ("Daily", "Full"):
                measurements(db, dump, kind, src, t, t + DAY)
        measurements(db, dump, "Month", src, 0, MONTH)
        for begin, end in [(0, 1), (1439, 1441), (20760, 20768), (20830, 20845),
                           (21015, 21030), (1, 43199), (43199, 43200)]:
            measurements(db, dump, "Period", src, begin, end)
    totals = verify_washes(db, dump)
    dump.finish()
    return totals


def fmt(value, digits=0):
    return format(value, f",.{digits}f").replace(",", " ").replace(".", ",")


def markdown(db, dump, totals):
    online_a, online_b, low, high, levels = db.execute("""
        SELECT sum(online_a),sum(online_b),min(b_d3),max(b_d3),count(distinct b_d3)
        FROM samples
    """).fetchone()
    labels = {"Daily": "Суточная по часам", "Full": "Суточная по минутам",
              "Month": "Месячная", "Period": "За выбранный период",
              "Filters": "Промывки за сутки", "WashStats": "Промывки по фильтрам"}
    lines = [
        "# Эшкакон · сверка ведомостей за июнь 2025 года",
        "",
        f"**Значения в Rust совпали с расчётом Python и SQL.** Сверены {fmt(MONTH)} кадров, "
        f"{sum(dump.sheets.values())} ведомостей и {fmt(sum(dump.rows.values()))} строки. "
        "Проверка относится к [демонстрационной базе](../tools/archive/README.md). "
        "Совпадение с рабочими ведомостями DOM2000 остаётся открытым вопросом.",
        "",
        "## Что проверено",
        "",
        "| Ведомость | Документов | Строк, включая итоги |",
        "|---|---:|---:|",
        *(f"| {label} | {dump.sheets[kind]} | {fmt(dump.rows[kind])} |"
          for kind, label in labels.items()),
        "",
        "Для A и B проверены все 30 суток с 720 часовыми интервалами на профиль. "
        "В каждой строке проверены значения и пропуски, подписи времени, "
        "точность числовых полей и минута перехода на схему. Для каждого профиля проверены "
        "ещё семь периодов, в том числе переход через полночь, один цикл промывки, "
        "два интервала без связи и неполные сутки на границах месяца.",
        "",
        "## Итоги месяца",
        "",
        "| Профиль | Получено, мин | Нет связи, мин | R1, м³ | R2, м³ | R3, м³ | R4, м³ | R1 + R2, м³ |",
        "|---|---:|---:|---:|---:|---:|---:|---:|",
    ]
    for src, valid in (("A", online_a), ("B", online_b)):
        sums = db.execute(f"""
            SELECT sum({src}_r1),sum({src}_r2),sum({src}_r3),sum({src}_r4),
                   sum({src}_r1+{src}_r2) FROM samples
        """).fetchone()
        volumes = " | ".join(fmt(v / 60, 2) for v in sums)
        lines.append(f"| {src} | {fmt(valid)} | {fmt(MONTH-valid)} | {volumes} |")
    lines.extend([
        "",
        "Объёмы неполные. За каждую минуту со связью к объёму прибавлен расход в м³/ч, "
        "делённый на 60. Итоги рассчитаны до округления. Для датчиков использованы "
        "средние по всем полученным минутам.",
        "",
        f"Для {totals[0]} промывок проверены начало и окончание, номер фильтра, "
        f"длительность и объём по A·R3. Всего {fmt(totals[1])} минут и "
        f"{fmt(totals[2], 2)} м³. Проверены количество, средний и максимальный объём "
        "для каждого из 12 фильтров и в целом.",
        "",
        "## Почему отличается «Всего» на экране и в печати",
        "",
        "Сверены две реконструкции старых расчётов. Часовые R1 и R2 "
        "приводятся к формату Single и складываются. В строке «DOM2000» результат округляется "
        "после каждого часа, половины округляются к ближайшему чётному. В строке «Печать» "
        "округление выполняется один раз в конце суток. При точной половине принято "
        "округление от нуля. Это допущение требует проверки по фактической печати QuickReport.",
        "",
        "В таблице приведены число суток с разными итогами за месяц и пример за 15 июня. "
        "В этот день в каждом профиле отсутствует 15 минут показаний.",
        "",
        "| Профиль | Суток с разницей | 15 июня, м³ | Экран, м³ | Печать, м³ | Экран − печать, м³ |",
        "|---|---:|---:|---:|---:|---:|",
    ])
    for src, days in dump.rounding.items():
        differences = sum(a != b for _, a, b in days)
        total, screen, printed = days[14]
        lines.append(f"| {src} | {differences} из {len(days)} | {fmt(total, 2)} | "
                     f"{fmt(screen)} | {fmt(printed)} | {screen - printed} |")
    lines.extend([
        "",
        "## Независимый расчёт",
        "",
        "1. [Выгрузка Rust](../crates/model/examples/audit.rs) передаёт значения кадров и "
        "ячеек модели до форматирования. [Проверка Python](../tools/archive/check_reports.py) "
        "читает ту же SQLite в режиме только для чтения. SQL рассчитывает "
        "суммы и средние отдельно для каждого интервала. Пустая ячейка отличается от нуля.",
        "2. Для каждого кадра проверены значения 21 канала, связь, сигнал мутности, промывка и резерв. "
        "Для каждого из восьми расходомеров оконные функции SQL складывают расходы "
        "от начала часа, суток и месяца до текущей минуты, исключая её. "
        "Проверены признаки неполных периодов. Циклы заново выделены по минутам работы фильтров "
        "и сопоставлены с таблицами промывок и событий.",
        f"3. По {fmt(online_b)} доступным показаниям B·D3 проверены три расчёта объёма "
        f"водохранилища. В базе {levels} разные отметки от {fmt(low, 2)} до {fmt(high, 2)} м. "
        "Варианты A и B рассчитаны в Python. Для третьего варианта проверена "
        "линейная интерполяция по [общей таблице](../crates/telemetry/reference/volume.csv). "
        "При потере связи B объёмы отсутствуют.",
        "",
        "Абсолютный допуск числового сравнения составляет 0,0000001 в единицах поля. "
        "Проверка охватывает данные модели. Макет печати, содержимое экспортированных "
        "файлов и производственные калибровки требуют отдельных проверок.",
        "",
        "## Как повторить",
        "",
        "Из корня проекта с Python 3.10 или новее и SQLite 3.25 или новее выполните",
        "",
        "```sh",
        "cargo run --release --locked -p eshkakon-model --example audit | python3 tools/archive/check_reports.py",
        "```",
        "",
        "Флаг `--markdown` у Python обновляет этот документ после успешной сверки.",
        "",
    ])
    return "\n".join(lines)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--markdown", action="store_true", help="Обновить docs/report-audit.md")
    args = parser.parse_args()
    sys.stdin.reconfigure(encoding="utf-8")  # UTF-8 TSV from Rust on every platform.
    dump = Dump(sys.stdin)
    with closing(sqlite3.connect(DEMO.as_uri() + "?mode=ro", uri=True)) as db:
        db.execute("BEGIN")
        totals = verify(db, dump)
        if args.markdown:
            output = ROOT / "docs/report-audit.md"
            output.parent.mkdir(exist_ok=True)
            output.write_text(markdown(db, dump, totals), encoding="utf-8")
    print(f"Проверено {MONTH} кадров, {sum(dump.sheets.values())} ведомостей, "
          f"{sum(dump.rows.values())} строки и {totals[0]} промывок. Значения совпали с расчётом.")


if __name__ == "__main__":
    main()
