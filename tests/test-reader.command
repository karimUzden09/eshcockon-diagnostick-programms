#!/bin/bash
set -eu
cd "$(dirname "$0")/.."
export ELES_BIN_DIR="$PWD/dist/eles-macos-arm64"
export READER_BIN="$PWD/dist/com-port-reader-macos-arm64/com_port_reader"
for bin in "$READER_BIN" "$ELES_BIN_DIR/eles-collector" "$ELES_BIN_DIR/eles-emulator"; do
    if [[ ! -x "$bin" ]]; then
        echo "Не найден исполняемый файл $bin" >&2
        exit 1
    fi
done
mkdir -p data
READER_DEMO_DIR=$(mktemp -d "$PWD/data/reader-demo.XXXXXXXX")
export READER_DEMO_DIR
echo "Проверка на виртуальных портах. Данные выдаёт эмулятор ЭЛЕС-320."
python3 -B tests/test_reader_pty.py -v
echo "Копии ответов эмулятора сохранены в $READER_DEMO_DIR"
