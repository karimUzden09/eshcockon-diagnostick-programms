#!/bin/bash
# Optional cross-build for the development Mac, with the locked windows-targets 0.52.6.
# Native MSVC builds on Windows do not use this script or the linker wrapper.
set -eu
cd "$(dirname "$0")/.."
package=eshkakon
if [[ ${1:-} == --collector ]]; then
    package=eshkakon-collector
    shift
elif [[ ${1:-} == --reader ]]; then
    package=com_port_reader
    shift
fi
prefix=${HOMEBREW_PREFIX:-/opt/homebrew}
tool="$prefix/opt/llvm/bin/llvm-dlltool"
sync="$prefix/opt/zig/lib/zig/libc/mingw/lib32/api-ms-win-core-synch-l1-2-0.def"
if [[ ! -x "$tool" || ! -f "$sync" || ! -d "$(rustc --print sysroot)/lib/rustlib/src/rust/library" ]]; then
    echo 'Для кросс-сборки нужны LLVM, Zig с MinGW и исходники стандартной библиотеки Rust.' >&2
    exit 1
fi
export BUILDROOT="${ESHKAKON_CROSS_DIR:-$PWD/target/cross-x86}"
mkdir -p "$BUILDROOT/bin" dist
export PATH="$BUILDROOT/bin:$prefix/opt/llvm/bin:$PATH"
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
export CARGO_TARGET_DIR="$BUILDROOT/target"
export ZIG_GLOBAL_CACHE_DIR="$BUILDROOT/zig-cache"
export ZIG_LOCAL_CACHE_DIR="$BUILDROOT/zig-local-cache"
export CARGO_TARGET_I686_PC_WINDOWS_GNULLVM_LINKER="$PWD/packaging/zig-link"
export CC_i686_pc_windows_gnullvm="$PWD/packaging/zig-cc-x86"
export AR_i686_pc_windows_gnullvm="$prefix/opt/llvm/bin/llvm-ar"
ln -sf "$tool" "$BUILDROOT/bin/i686-w64-mingw32-dlltool"
ln -sf "$tool" "$BUILDROOT/bin/dlltool"
"$tool" -m i386 -d "$sync" -k -l "$BUILDROOT/bin/sync.a"
# Homebrew's Rust distribution provides std sources, but not the Windows libraries.
RUSTC_BOOTSTRAP=1 cargo -Zbuild-std=std,panic_abort build --release --no-default-features \
    --locked --target i686-pc-windows-gnullvm -p "$package" -j 4 "$@"
# Start with an empty directory so updates cannot retain old ZIP entries.
stage=$(mktemp -d "$BUILDROOT/windows-x86.XXXXXXXX")
if [[ $package == com_port_reader ]]; then
    cp "$CARGO_TARGET_DIR/i686-pc-windows-gnullvm/release/com_port_reader.exe" "$stage/"
    cp crates/com-port-reader/README.md "$stage/"
    zip -q -j "$stage/com-port-reader-windows-x86.zip" "$stage/com_port_reader.exe" "$stage/README.md"
    mkdir -p dist/com-port-reader-windows-x86
    mv -f "$stage/com-port-reader-windows-x86.zip" dist/
    mv -f "$stage"/* dist/com-port-reader-windows-x86/
    rmdir "$stage"
    file dist/com-port-reader-windows-x86/com_port_reader.exe
    exit 0
fi
if [[ $package == eshkakon-collector ]]; then
    cp "$CARGO_TARGET_DIR/i686-pc-windows-gnullvm/release/"eles-{collector,emulator}.exe "$stage"
    cp docs/collector.md "$stage/README.md"
    cp packaging/eles-demo.cmd "$stage/"
    zip -q -j "$stage/eles-windows-x86.zip" "$stage"/*.exe "$stage/README.md" "$stage/eles-demo.cmd"
    mkdir -p dist/eles-windows-x86
    mv -f "$stage/eles-windows-x86.zip" dist/
    mv -f "$stage"/* dist/eles-windows-x86/
    rmdir "$stage"
    file dist/eles-windows-x86/*.exe
    exit 0
fi
cp "$CARGO_TARGET_DIR/i686-pc-windows-gnullvm/release/eshkakon.exe" "$stage/eshkakon-x86.exe"
cp data/demo-30d.sqlite "$stage/demo-30d.sqlite"
cp data/eles-example.sqlite packaging/eshkakon-emulator.cmd "$stage/"
zip -q -j "$stage/eshkakon-windows-x86.zip" "$stage/eshkakon-x86.exe" "$stage/demo-30d.sqlite" "$stage/eles-example.sqlite" "$stage/eshkakon-emulator.cmd"
mv -f "$stage/eshkakon-x86.exe" "$stage/demo-30d.sqlite" "$stage/eles-example.sqlite" "$stage/eshkakon-emulator.cmd" "$stage/eshkakon-windows-x86.zip" dist/
rmdir "$stage"
file dist/eshkakon-x86.exe
