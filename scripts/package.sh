#!/usr/bin/env bash
# Build a release and assemble a portable, distributable archive under dist/.
#
#   Linux  -> dist/wac-<version>-<arch>-linux.zip      (Info-ZIP keeps the exec bit)
#   macOS  -> dist/wac-<version>-<arch>-macos.tar.gz
#
# The archive is run-in-place: it ships the binary, the two bundled skins, the
# demo track, the AVS + MilkDrop visualizer plugins (under vis/, auto-loaded
# from beside the binary) with both preset sets, the fetch-presets.sh preset
# downloader, and the README. No install step is required; scripts/install.sh
# remains for source-tree installs.
# dist/SHA256SUMS is updated in place after packaging (this artifact's line is
# replaced; other platforms' lines are kept).
set -euo pipefail

cd "$(dirname "$(readlink -f "$0")")/.."

version="$(grep -E '^version' Cargo.toml | head -1 | cut -d'"' -f2)"
arch="$(uname -m)"
case "$(uname -s)" in
    Darwin) plat=macos; dylib=dylib; archive_ext=tar.gz; runtime="Requires macOS (audio via CoreAudio)." ;;
    *)      plat=linux; dylib=so;    archive_ext=zip;    runtime="Requires a Wayland session and ALSA at runtime." ;;
esac
if [[ "$archive_ext" == zip ]]; then
    command -v zip >/dev/null || { echo "error: zip not found — install it (Arch: sudo pacman -S zip)" >&2; exit 1; }
fi
name="wac-${version}-${arch}-${plat}"
stage="dist/$name"

echo ">> building release…"
scripts/build.sh

echo ">> staging $stage…"
rm -rf "$stage"
mkdir -p "$stage/skins" "$stage/vis"

cp target/release/wac "$stage/"
# Visualizer plugins (AVS + MilkDrop) — beside the binary so the app auto-loads
# them. Every platform's archive ships *both* plugins and *both* preset sets, so
# a missing piece is a hard error: silently skipping one is how a release went
# out without MilkDrop in it.
for p in avs milkdrop; do
    lib="target/release/lib$p.$dylib"
    [[ -f "$lib" ]] || { echo "error: $lib not built — run scripts/build.sh" >&2; exit 1; }
    cp "$lib" "$stage/vis/"
done
# Bundled presets for both vis plugins (also self-seeded on first run).
for spec in "avs:avs:.avs" "milkdrop:milkdrop:.milk"; do
    IFS=: read -r crate sub ext <<<"$spec"
    compgen -G "$crate/presets/*$ext" >/dev/null \
        || { echo "error: no $ext presets in $crate/presets/" >&2; exit 1; }
    mkdir -p "$stage/vis/$sub/presets"
    cp "$crate"/presets/*"$ext" "$stage/vis/$sub/presets/"
done
# The two skins WAC ships with (cyber is the default; wac is the branded skin).
for s in cyber.wsz wac.wsz; do
    [[ -f "skins/$s" ]] || { echo "error: skins/$s missing" >&2; exit 1; }
    cp "skins/$s" "$stage/skins/"
done
# Demo track: queued automatically on a fresh launch (empty playlist).
[[ -f assets/demo.mp3 ]] && cp assets/demo.mp3 "$stage/"
[[ -f README.md ]] && cp README.md "$stage/"
# The classic MilkDrop preset packs are third-party copyrighted work and are
# never bundled; ship the standalone downloader instead (it defaults to the
# user's config dir, so it works from inside the unpacked archive).
cp scripts/fetch-presets.sh "$stage/"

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

The ~550 classic MilkDrop presets are copyrighted by their authors and not
bundled; run ./fetch-presets.sh to download them (plus the texture pack) into
~/.config/wac/vis/milkdrop/. Add --cream for the ~9700-preset community pack.

$runtime Config lives in ~/.config/wac/config.toml. Drop extra .wsz skins in
skins/, DSP plugin .$dylib files in ~/.config/wac/plugins/, and extra presets
in ~/.config/wac/vis/avs/presets/ (.avs) / ~/.config/wac/vis/milkdrop/presets/
(.milk).
EOF

archive="dist/$name.$archive_ext"
rm -f "$archive"
case "$archive_ext" in
    zip) ( cd dist && zip -qry "$name.zip" "$name" ) ;;
    *)   tar -C dist -czf "$archive" "$name" ;;
esac
rm -rf "$stage"

# Refresh this artifact's line in dist/SHA256SUMS, keeping other platforms'
# lines (each platform's package script maintains its own entry).
echo ">> updating dist/SHA256SUMS…"
(
    cd dist
    sum=(sha256sum)
    command -v sha256sum >/dev/null || sum=(shasum -a 256) # macOS
    touch SHA256SUMS
    grep -v " $name.$archive_ext\$" SHA256SUMS >SHA256SUMS.tmp || true
    "${sum[@]}" "$name.$archive_ext" >>SHA256SUMS.tmp
    LC_ALL=C sort -k2 SHA256SUMS.tmp >SHA256SUMS
    rm SHA256SUMS.tmp
)

echo
echo "packaged: $archive"
ls -lh "$archive"
grep " $name.$archive_ext\$" dist/SHA256SUMS
