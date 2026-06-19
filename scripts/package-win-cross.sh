#!/usr/bin/env bash
# Cross-compile the Windows build from a Linux host and assemble the portable
# zip under dist/. Mirrors scripts/package.ps1's staging layout exactly, so the
# resulting dist/wac-<version>-<arch>-windows.zip is identical in structure to a
# native Windows package.
#
# Requirements (Arch): rustup target add x86_64-pc-windows-gnu; pacman -S mingw-w64-gcc
#
#   -> dist/wac-<version>-x86_64-windows.zip
#
# The full audio/UI dependency chain (cpal->WASAPI, wgpu->windows-rs/ash,
# symphonia/zip/image) is pure Rust for the Windows target, so no C toolchain
# beyond the mingw linker is needed. The .exe is built here but can only be
# functionally verified on real Windows.
set -euo pipefail

cd "$(dirname "$(readlink -f "$0")")/.."

target="x86_64-pc-windows-gnu"
version="$(grep -E '^version' Cargo.toml | head -1 | cut -d'"' -f2)"
name="wac-${version}-x86_64-windows"
stage="dist/$name"
bin="target/$target/release"

echo ">> cross-building release for $target…"
CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER="${CARGO_TARGET_X86_64_PC_WINDOWS_GNU_LINKER:-x86_64-w64-mingw32-gcc}" \
    cargo build --release --workspace --target "$target"

[[ -f "$bin/wac.exe" ]] || { echo "error: $bin/wac.exe not found" >&2; exit 1; }

echo ">> staging $stage…"
rm -rf "$stage"
mkdir -p "$stage/skins" "$stage/vis"

cp "$bin/wac.exe" "$stage/"

# Visualizer plugin (AVS) — shipped under vis\ so the user can drop it into
# %APPDATA%\wac\vis\ where the app loads vis plugins from.
[[ -f "$bin/avs.dll" ]] && cp "$bin/avs.dll" "$stage/vis/"
# Bundled AVS presets -> vis\avs\presets\ (also self-seeded on first run).
if compgen -G 'avs/presets/*.avs' >/dev/null; then
    mkdir -p "$stage/vis/avs/presets"
    cp avs/presets/*.avs "$stage/vis/avs/presets/"
fi

# The two skins WAC ships with (cyber is the default; wac is the branded skin).
for s in cyber.wsz wac.wsz; do
    if [[ -f "skins/$s" ]]; then cp "skins/$s" "$stage/skins/"; else echo "warning: skins/$s missing" >&2; fi
done

# Bundled demo track: loaded automatically on a fresh launch (empty playlist).
[[ -f assets/demo.mp3 ]] && cp assets/demo.mp3 "$stage/"
[[ -f README.md ]] && cp README.md "$stage/"

cat > "$stage/INSTALL.txt" <<EOF
wac ${version} - Winamp clone (Windows build)

Run in place (double-click wac.exe, or):
  .\\wac.exe skins\\cyber.wsz

On first launch (empty playlist) the bundled demo.mp3 is queued automatically —
just press play to test audio + the visualizer. Play your own files with
  .\\wac.exe --play "C:\\path\\to\\song.mp3"

The AVS visualizer plugin in vis\\ is auto-loaded from beside wac.exe — just open
the AVS window from the main window. In it: <- -> cycle presets, r = random,
Tab = picker, Enter = load. Presets self-seed into %APPDATA%\\wac\\vis\\avs\\presets\\.

Config is stored in %APPDATA%\\wac\\config.toml. Drop extra .wsz skins in skins\\,
DSP plugin .dll files in %APPDATA%\\wac\\plugins\\, and AVS presets (.avs) in
%APPDATA%\\wac\\vis\\avs\\presets\\.

Note: this build was cross-compiled on Linux (x86_64-pc-windows-gnu).
EOF

zip="dist/$name.zip"
rm -f "$zip"
( cd dist && zip -qr "$name.zip" "$name" )
rm -rf "$stage"

echo
echo "packaged: $zip"
ls -lh "$zip"
