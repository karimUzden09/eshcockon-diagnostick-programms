"""Create the two demo fixtures for a clean checkout. Never write into an existing DB."""
from contextlib import closing
import os
from pathlib import Path
import sqlite3
import subprocess
from tempfile import TemporaryDirectory

from generate_demo import OUTPUT, generate

ROOT = Path(__file__).resolve().parents[2]
EXAMPLE = OUTPUT.with_name("eles-example.sqlite")


def check_file(path, sql, expected):
    if path.is_symlink() or not path.is_file():
        raise ValueError(f"Ожидался обычный файл {path}")
    with closing(sqlite3.connect(path.as_uri() + "?mode=ro", uri=True)) as db:
        if db.execute(sql).fetchone() != expected:
            raise ValueError(f"Файл {path} не соответствует примеру. Существующие данные сохранены.")


def example():
    # Keep a partial session out of the installation and off the operator's DB.
    sql = """SELECT mode, (SELECT count(*) FROM runs WHERE state='stopped'),
                    (SELECT count(*) FROM samples), (SELECT count(*) FROM counters)
             FROM config WHERE id=1"""
    expected = ("demo", 3, 298, 300)
    if EXAMPLE.exists() or EXAMPLE.is_symlink():
        check_file(EXAMPLE, sql, expected)
        return
    with TemporaryDirectory(dir=EXAMPLE.parent) as tmp:
        path = Path(tmp) / "example.sqlite"
        for profile, count, extra in (("A", 144, []), ("B", 144, []),
                                      ("A", 12, ["--fault-every", "5"])):
            subprocess.run([
                "cargo", "run", "--locked", "--bin", "eles-collector", "-p", "eshkakon-collector",
                "--", "--demo", "--db", str(path), "--interval-ms", "5",
                "--profile", profile, "--count", str(count), *extra,
            ], cwd=ROOT, check=True)
        check_file(path, sql, expected)
        os.link(path, EXAMPLE)


def main():
    if not OUTPUT.exists():
        generate()
    check_file(OUTPUT, """SELECT value, (SELECT count(*) FROM samples)
                          FROM meta WHERE key='kind'""", ("eshkakon-demo", 43200))
    example()
    print(f"Демонстрационные базы готовы в {OUTPUT.parent}")


if __name__ == "__main__":
    try:
        main()
    except (OSError, sqlite3.Error, ValueError, subprocess.CalledProcessError) as err:
        raise SystemExit(f"Ошибка подготовки примеров. {err}") from err
