#!/bin/sh
set -eu
cd "$(dirname "$0")/.."
cargo build --locked --release --features gpu "$@"
app="dist/Эшкакон.app"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp packaging/Info.plist "$app/Contents/Info.plist"
cp packaging/eshkakon.icns "$app/Contents/Resources/eshkakon.icns"
# Replace the executable without truncating the image of a running demo.
exe="$app/Contents/MacOS/eshkakon"
cp "${CARGO_TARGET_DIR:-target}/release/eshkakon" "$exe.new.$$"
mv -f "$exe.new.$$" "$exe"
archive="$app/Contents/Resources/demo-30d.sqlite"
cp data/demo-30d.sqlite "$archive.new.$$"
mv -f "$archive.new.$$" "$archive"
example="$app/Contents/Resources/eles-example.sqlite"
cp data/eles-example.sqlite "$example.new.$$"
mv -f "$example.new.$$" "$example"
cp packaging/eshkakon-emulator.command dist/
chmod +x dist/eshkakon-emulator.command
plutil -lint "$app/Contents/Info.plist"
codesign --force --sign - "$app"
codesign --verify --strict "$app"
(
    cd dist
    zip -qr "eshkakon-macos-arm64.$$.zip" Эшкакон.app eshkakon-emulator.command -x '*/.DS_Store'
    mv -f "eshkakon-macos-arm64.$$.zip" eshkakon-macos-arm64.zip
)
