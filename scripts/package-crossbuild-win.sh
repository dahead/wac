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

# Visualizer plugins (AVS + MilkDrop) — beside the binary so the app
# auto-loads them from vis\.
[[ -f "$bin/avs.dll" ]] && cp "$bin/avs.dll" "$stage/vis/"
[[ -f "$bin/milkdrop.dll" ]] && cp "$bin/milkdrop.dll" "$stage/vis/"
# Bundled presets for both vis plugins (also self-seeded on first run).
if compgen -G 'avs/presets/*.avs' >/dev/null; then
    mkdir -p "$stage/vis/avs/presets"
    cp avs/presets/*.avs "$stage/vis/avs/presets/"
fi
if compgen -G 'milkdrop/presets/*.milk' >/dev/null; then
    mkdir -p "$stage/vis/milkdrop/presets"
    cp milkdrop/presets/*.milk "$stage/vis/milkdrop/presets/"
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

The AVS and MilkDrop visualizer plugins in vis\\ are auto-loaded from beside
wac.exe — just open the vis window from the main window (the settings panel's
VIS PLUGIN row switches between them). In it: <- -> cycle presets, r = random,
Tab = picker, Enter = load. Presets self-seed into
%APPDATA%\\wac\\vis\\avs\\presets\\ and %APPDATA%\\wac\\vis\\milkdrop\\presets\\.

Config is stored in %APPDATA%\\wac\\config.toml. Drop extra .wsz skins in skins\\,
DSP plugin .dll files in %APPDATA%\\wac\\plugins\\, and extra presets
(.avs/.milk) in the vis preset folders above.

Note: this build was cross-compiled on Linux (x86_64-pc-windows-gnu).
EOF

zip="dist/$name.zip"
rm -f "$zip"
( cd dist && zip -qr "$name.zip" "$name" )
rm -rf "$stage"

# Refresh this artifact's line in dist/SHA256SUMS, keeping other platforms'
# lines (each platform's package script maintains its own entry).
echo ">> updating dist/SHA256SUMS…"
(
    cd dist
    touch SHA256SUMS
    grep -v " $name.zip\$" SHA256SUMS >SHA256SUMS.tmp || true
    sha256sum "$name.zip" >>SHA256SUMS.tmp
    LC_ALL=C sort -k2 SHA256SUMS.tmp >SHA256SUMS
    rm SHA256SUMS.tmp
)

echo
echo "packaged: $zip"
ls -lh "$zip"
grep " $name.zip\$" dist/SHA256SUMS
