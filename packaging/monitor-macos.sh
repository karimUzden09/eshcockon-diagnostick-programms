#!/bin/sh
# Build the standalone CPU-rendered inspector plus the matching CLI.
set -eu
cd "$(dirname "$0")/.."
cargo build --locked --release --bins -p serial-monitor -p com_port_reader "$@"
release="${CARGO_TARGET_DIR:-target}/release"
name=serial-monitor-macos-arm64
out="dist/$name"
mkdir -p dist
stage=$(mktemp -d "$PWD/dist/.monitor.XXXXXXXX")
trap 'rm -rf "$stage"' EXIT
pkg="$stage/$name"
bundle="Serial Monitor.app"
app="$pkg/$bundle"
mkdir -p "$app/Contents/MacOS" "$app/Contents/Resources"
cp packaging/monitor.plist "$app/Contents/Info.plist"
cp packaging/monitor.icns "$app/Contents/Resources/"
cp "$release/serial-monitor" "$app/Contents/MacOS/"
cp "$release/com_port_reader" "$pkg/"
plutil -lint "$app/Contents/Info.plist"
for bin in "$app/Contents/MacOS/serial-monitor" "$pkg/com_port_reader"; do
    lipo "$bin" -verify_arch arm64
done
for item in "$app" "$pkg/com_port_reader"; do
    codesign --force --sign - "$item"
    codesign --verify --strict "$item"
done
cp docs/serial-monitor.md "$pkg/README.md"
cp docs/diagnostic-format.md "$pkg/"
cp crates/com-port-reader/README.md "$pkg/CLI.md"
(
    cd "$pkg"
    ./com_port_reader --demo A --cycles 5 --fault-every 3 --archive demo-A.zip
    ./com_port_reader --analyze demo-A.zip
)

# ZIP only the new staging directory. Never include a previous local recording.
(cd "$stage" && zip -qr "$name.zip" "$name" -x '*/.DS_Store')
unzip -tq "$stage/$name.zip"
test ! -L "$out"
mkdir -p "$out"
# Replace only our signed app and known outputs, leaving other files alone.
if [ -e "$out/$bundle" ]; then
    codesign --verify --strict "$out/$bundle"
    test "$(plutil -extract CFBundleIdentifier raw "$out/$bundle/Contents/Info.plist")" = local.ars-vod.serial-monitor
    mv "$out/$bundle" "$stage/previous.app"
fi
mv "$app" "$out/"
for item in com_port_reader README.md CLI.md diagnostic-format.md demo-A.zip; do
    mv -f "$pkg/$item" "$out/$item"
done
mv -f "$stage/$name.zip" "$out.zip"
echo "$out.zip"
