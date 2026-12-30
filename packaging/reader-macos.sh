#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
cargo build --package com_port_reader --release --locked "$@"
out=dist/com-port-reader-macos-arm64
mkdir -p "$out"
bin="$out/com_port_reader"
cp "${CARGO_TARGET_DIR:-target}/release/com_port_reader" "$bin.new.$$"
codesign --force --sign - "$bin.new.$$"
codesign --verify --strict "$bin.new.$$"
mv -f "$bin.new.$$" "$bin"
cp crates/com-port-reader/README.md "$out/"
# Archive only the program and instructions, even if a capture is next to it.
zip -q -j "$out.$$.zip" "$bin" "$out/README.md"
mv -f "$out.$$.zip" "$out.zip"
file "$bin"
