#!/usr/bin/env bash
# Download real-world MilkDrop preset packs for the milkdrop vis plugin.
#
# Presets are copyrighted by their authors and not committed to this repo.
# This fetches from the projectM preset mirrors on GitHub:
#   presets-milkdrop-original     (~400 presets shipped with classic MilkDrop)
#   presets-milkdrop-texture-pack (images used by presets via sampler_<name>)
#   presets-cream-of-the-crop     (~9700 community presets — only with --cream)
#
# Files land where the plugin scans at startup:
#   <dest>/presets/<pack>/**.milk   (recursive scan)
#   <dest>/textures/                (custom-texture lookup dir)
#
# No public mirror of classic AVS preset packs exists; drop your own .avs
# files into ~/.config/wac/vis/avs/presets instead.
#
# Idempotent: a pack whose target directory already has files is skipped.
#
# Usage:
#   scripts/fetch-presets.sh [--cream] [DEST_DIR]
#   (default DEST_DIR: ${XDG_CONFIG_HOME:-~/.config}/wac/vis/milkdrop)
set -euo pipefail

cream=0
dest=""
for arg in "$@"; do
    case "$arg" in
        --cream) cream=1 ;;
        *) dest="$arg" ;;
    esac
done
if [[ -z "$dest" ]]; then
    dest="${XDG_CONFIG_HOME:-$HOME/.config}/wac/vis/milkdrop"
fi

fetch_pack() {
    local repo="$1" subdir="$2" target="$3" pattern="$4"
    if [[ -d "$target" ]] && [[ -n "$(ls -A "$target" 2>/dev/null)" ]]; then
        echo ">> $(basename "$target") already present — skipping"
        return
    fi
    echo ">> fetching $repo"
    local tmp
    tmp="$(mktemp -d)"
    trap 'rm -rf "$tmp"' RETURN
    curl -fSL --retry 3 -o "$tmp/pack.tar.gz" \
        "https://codeload.github.com/projectM-visualizer/$repo/tar.gz/refs/heads/master"
    tar -xzf "$tmp/pack.tar.gz" -C "$tmp"
    mkdir -p "$target"
    local src="$tmp/$repo-master/$subdir"
    local n=0
    while IFS= read -r -d '' f; do
        cp "$f" "$target/"
        n=$((n + 1))
    done < <(find "$src" -type f \( $pattern \) -print0)
    echo "   $n files -> $target"
}

fetch_pack presets-milkdrop-original "Milkdrop-Original" \
    "$dest/presets/milkdrop-original" "-iname *.milk"
fetch_pack presets-milkdrop-texture-pack "textures" \
    "$dest/textures" "-iname *.jpg -o -iname *.png -o -iname *.tga -o -iname *.bmp"
if [[ "$cream" == 1 ]]; then
    fetch_pack presets-cream-of-the-crop "" \
        "$dest/presets/cream-of-the-crop" "-iname *.milk"
fi

echo
echo "presets under $dest/presets/:"
find "$dest/presets" -iname '*.milk' | wc -l
