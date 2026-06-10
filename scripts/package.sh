#!/usr/bin/env bash
# Build a release and assemble a portable, distributable archive under dist/.
#
#   Linux  -> dist/wac-<version>-<arch>-linux.tar.gz
#   macOS  -> dist/wac-<version>-<arch>-macos.tar.gz
#
# The archive is run-in-place: it ships the binary, the two bundled skins, the
# demo track, the AVS visualizer plugin (under vis/, auto-loaded from beside the
# binary) and its presets, the example DSP plugin, and the README. No install
# step is required; scripts/install.sh remains for source-tree installs.
set -euo pipefail

cd "$(dirname "$(readlink -f "$0")")/.."

version="$(grep -E '^version' Cargo.toml | head -1 | cut -d'"' -f2)"
arch="$(uname -m)"
case "$(uname -s)" in
    Darwin) plat=macos; dylib=dylib; runtime="Requires macOS (audio via CoreAudio)." ;;
    *)      plat=linux; dylib=so;    runtime="Requires a Wayland session and ALSA at runtime." ;;
esac
name="wac-${version}-${arch}-${plat}"
stage="dist/$name"

echo ">> building release…"
scripts/build.sh

echo ">> staging $stage…"
rm -rf "$stage"
mkdir -p "$stage/skins" "$stage/vis"

cp target/release/wac "$stage/"
# Example DSP plugin under plugins/ (NOT auto-loaded — see plugins/README.txt).
if [[ -f "target/release/libwac_plugin_tremolo.$dylib" ]]; then
    mkdir -p "$stage/plugins"
    cp "target/release/libwac_plugin_tremolo.$dylib" "$stage/plugins/"
    cat > "$stage/plugins/README.txt" <<PLUGIN_EOF
Example external DSP plugin (a tremolo / volume LFO). It is NOT loaded
automatically. To try it, copy it into the DSP-plugins folder and enable it in
the app's DSP Plugins panel:

  mkdir -p ~/.config/wac/plugins
  cp plugins/libwac_plugin_tremolo.$dylib ~/.config/wac/plugins/

It's a reference for writing your own DSP plugins (the dsp crate's DspPlugin
trait + export_plugin! macro). wac already has ~16 built-in DSP effects.
PLUGIN_EOF
fi
# Visualizer plugin (AVS) — beside the binary so the app auto-loads it.
[[ -f "target/release/libavs.$dylib" ]] && cp "target/release/libavs.$dylib" "$stage/vis/"
# Bundled AVS presets (also self-seeded on first run).
if compgen -G 'avs/presets/*.avs' >/dev/null; then
    mkdir -p "$stage/vis/avs/presets"
    cp avs/presets/*.avs "$stage/vis/avs/presets/"
fi
# The two skins WAC ships with (cyber is the default; wac is the branded skin).
for s in cyber.wsz wac.wsz; do
    if [[ -f "skins/$s" ]]; then cp "skins/$s" "$stage/skins/"; else echo "warning: skins/$s missing" >&2; fi
done
# Demo track: queued automatically on a fresh launch (empty playlist).
[[ -f assets/demo.mp3 ]] && cp assets/demo.mp3 "$stage/"
[[ -f README.md ]] && cp README.md "$stage/"

cat > "$stage/INSTALL" <<EOF
wac ${version} — Winamp-skinned audio player (${plat})

Run in place:
  ./wac                  # default skin (skins/cyber.wsz)
  ./wac skins/wac.wsz    # the branded skin

On first launch (empty playlist) the bundled demo.mp3 is queued automatically —
press play to test audio + the visualizer.

The AVS visualizer plugin in vis/ is auto-loaded from beside the binary; open
the AVS window from the main window. In it: ←/→ cycle presets, r = random,
Tab = picker, Enter = load. Presets self-seed into ~/.config/wac/vis/avs/presets/.

$runtime Config lives in ~/.config/wac/config.toml. Drop extra .wsz skins in
skins/, DSP plugin .$dylib files in ~/.config/wac/plugins/, and AVS presets
(.avs) in ~/.config/wac/vis/avs/presets/.
EOF

tarball="dist/$name.tar.gz"
tar -C dist -czf "$tarball" "$name"
rm -rf "$stage"

echo
echo "packaged: $tarball"
ls -lh "$tarball"
