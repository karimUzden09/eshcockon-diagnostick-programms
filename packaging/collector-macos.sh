#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
cargo build --locked --release --bins -p eshkakon-collector "$@"
out=dist/eles-macos-arm64
mkdir -p "$out"
for name in eles-collector eles-emulator; do
    cp "${CARGO_TARGET_DIR:-target}/release/$name" "$out/$name.new.$$"
    codesign --force --sign - "$out/$name.new.$$"
    codesign --verify --strict "$out/$name.new.$$"
    mv -f "$out/$name.new.$$" "$out/$name"
done
cp packaging/eles-demo.command "$out/"
chmod +x "$out/eles-demo.command"
cp docs/collector.md "$out/README.md"
# Exclude any local archives and lock files on repeat builds.
(cd dist && zip -q "eles-macos-arm64.$$.zip" eles-macos-arm64/eles-collector eles-macos-arm64/eles-emulator eles-macos-arm64/eles-demo.command eles-macos-arm64/README.md)
mv "dist/eles-macos-arm64.$$.zip" dist/eles-macos-arm64.zip
