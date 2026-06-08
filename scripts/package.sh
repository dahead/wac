#!/usr/bin/env bash
# Build a release and assemble a distributable tarball under dist/.
#
# Produces: dist/wac-<version>-<arch>-linux.tar.gz
# containing the binary, bundled skins, the example plugin, install scripts,
# and docs.
set -euo pipefail

cd "$(dirname "$(readlink -f "$0")")/.."

version="$(grep -E '^version' Cargo.toml | head -1 | cut -d'"' -f2)"
arch="$(uname -m)"
name="wac-${version}-${arch}-linux"
stage="dist/$name"

echo ">> building release…"
scripts/build.sh

echo ">> staging $stage…"
rm -rf "$stage"
mkdir -p "$stage/skins" "$stage/scripts"
cp target/release/wac "$stage/"
cp target/release/libwac_plugin_tremolo.so "$stage/"
# Only the public default skins (fetched on demand) — not the user's local skins.
scripts/fetch-skins.sh "$stage/skins"
cp scripts/install.sh scripts/uninstall.sh scripts/fetch-skins.sh "$stage/scripts/"
cp ROADMAP.md "$stage/" 2>/dev/null || true
[[ -f README.md ]] && cp README.md "$stage/"

cat > "$stage/INSTALL" <<EOF
wac ${version} — Wayland Winamp clone

Run in place:
  ./wac skins/base-2.91.wsz

Install (per-user, no root):
  scripts/install.sh

Requires a Wayland session and ALSA at runtime. Drop extra .wsz skins in
skins/ and DSP plugin .so files in ~/.config/wac/plugins/.
EOF

tarball="dist/$name.tar.gz"
tar -C dist -czf "$tarball" "$name"
rm -rf "$stage"

echo
echo "packaged: $tarball"
ls -lh "$tarball"
