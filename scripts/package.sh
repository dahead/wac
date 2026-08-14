#!/usr/bin/env bash
# Build a release and assemble a portable, distributable archive under dist/.
#
#   Linux  -> dist/wac-<version>-<arch>-linux.tar.gz
#   macOS  -> dist/wac-<version>-<arch>-macos.tar.gz
#
# The archive is run-in-place: it ships the binary, the two bundled skins, the
# demo track, the AVS + MilkDrop visualizer plugins (under vis/, auto-loaded
# from beside the binary) with both preset sets, and the README. No install
# step is required; scripts/install.sh remains for source-tree installs.
# dist/SHA256SUMS is updated in place after packaging (this artifact's line is
# replaced; other platforms' lines are kept).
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
# Visualizer plugins (AVS + MilkDrop) — beside the binary so the app auto-loads them.
[[ -f "target/release/libavs.$dylib" ]] && cp "target/release/libavs.$dylib" "$stage/vis/"
[[ -f "target/release/libmilkdrop.$dylib" ]] && cp "target/release/libmilkdrop.$dylib" "$stage/vis/"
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

The AVS and MilkDrop visualizer plugins in vis/ are auto-loaded from beside the
binary; open the vis window from the main window (the settings panel's
VIS PLUGIN row switches between them). In it: ←/→ cycle presets, r = random,
Tab = picker, Enter = load. Presets self-seed into
~/.config/wac/vis/{avs,milkdrop}/presets/.

$runtime Config lives in ~/.config/wac/config.toml. Drop extra .wsz skins in
skins/, DSP plugin .$dylib files in ~/.config/wac/plugins/, and extra presets
in ~/.config/wac/vis/avs/presets/ (.avs) / ~/.config/wac/vis/milkdrop/presets/
(.milk).
EOF

tarball="dist/$name.tar.gz"
tar -C dist -czf "$tarball" "$name"
rm -rf "$stage"

# Refresh this artifact's line in dist/SHA256SUMS, keeping other platforms'
# lines (each platform's package script maintains its own entry).
echo ">> updating dist/SHA256SUMS…"
(
    cd dist
    sum=(sha256sum)
    command -v sha256sum >/dev/null || sum=(shasum -a 256) # macOS
    touch SHA256SUMS
    grep -v " $name.tar.gz\$" SHA256SUMS >SHA256SUMS.tmp || true
    "${sum[@]}" "$name.tar.gz" >>SHA256SUMS.tmp
    LC_ALL=C sort -k2 SHA256SUMS.tmp >SHA256SUMS
    rm SHA256SUMS.tmp
)

echo
echo "packaged: $tarball"
ls -lh "$tarball"
grep " $name.tar.gz\$" dist/SHA256SUMS
