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
mkdir -p "$stage/skins" "$stage/scripts" "$stage/vis"
cp target/release/wac "$stage/"
cp target/release/libwac_plugin_tremolo.so "$stage/"
# Visualizer plugin (AVS). Shipped under vis/ so install.sh / the user can drop
# it into ~/.config/wac/vis/ where the app loads vis plugins from.
[[ -f target/release/libavs.so ]] && cp target/release/libavs.so "$stage/vis/"
# Bundled AVS presets -> vis/avs/presets/ (the app also self-seeds these on
# first run, but shipping them makes the files visible and editable).
if compgen -G 'avs/presets/*.avs' >/dev/null; then
    mkdir -p "$stage/vis/avs/presets"
    cp avs/presets/*.avs "$stage/vis/avs/presets/"
fi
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

For the visualizer (the AVS window), copy the bundled vis plugin into place once:
  mkdir -p ~/.config/wac/vis && cp vis/libavs.so ~/.config/wac/vis/
(scripts/install.sh does this for you.)

The bundled AVS presets in vis/avs/presets/ are seeded automatically on first
run; scripts/install.sh also installs them. In the AVS window: ←/→ cycle
presets, r = random, Tab = picker, Enter = load.

Requires a Wayland session and ALSA at runtime. Drop extra .wsz skins in
skins/, DSP plugin .so files in ~/.config/wac/plugins/, vis plugin .so files
in ~/.config/wac/vis/, and AVS presets (.avs) in ~/.config/wac/vis/avs/presets/.
EOF

tarball="dist/$name.tar.gz"
tar -C dist -czf "$tarball" "$name"
rm -rf "$stage"

echo
echo "packaged: $tarball"
ls -lh "$tarball"
