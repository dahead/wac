#!/usr/bin/env bash
# Download real-world AVS presets from visbot/vis_avs for LOCAL testing only.
#
# Fetches the classic .avs presets from
# https://github.com/visbot/vis_avs/tree/main/avs/vis_avs/presets into
# avs/presets-test/ (gitignored) and copies them into the runtime vis-presets
# dir (~/.config/wac/vis/avs/presets) so the running app can load them.
#
# These third-party presets exercise the AVS parser/engine against real content
# — they are NOT bundled and NOT deployed (package.sh / install.sh ship only the
# in-house presets in avs/presets/).
set -euo pipefail

cd "$(dirname "$(readlink -f "$0")")/.."
dest="avs/presets-test"
mkdir -p "$dest"

api="https://api.github.com/repos/visbot/vis_avs/contents/avs/vis_avs/presets"
echo ">> listing $api"
# Pull the raw download URLs for *.avs files (one per line).
urls=$(curl -fsSL -H 'User-Agent: wac-fetch-avs-presets' "$api" \
    | grep -oE '"download_url": *"[^"]+\.avs"' \
    | sed -E 's/.*"(https[^"]+)"/\1/')

count=0
while IFS= read -r url; do
    [[ -z "$url" ]] && continue
    # Decode %20 etc. in the basename for a readable local filename.
    name=$(basename "$url" | sed 's/%20/ /g')
    curl -fsSL -H 'User-Agent: wac-fetch-avs-presets' "$url" -o "$dest/$name"
    count=$((count + 1))
done <<< "$urls"

runtime="${XDG_CONFIG_HOME:-$HOME/.config}/wac/vis/avs/presets"
mkdir -p "$runtime"
cp "$dest"/*.avs "$runtime"/

echo
echo "fetched $count presets:"
echo "  repo (gitignored): $dest"
echo "  runtime (loaded):  $runtime"
