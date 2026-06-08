#!/usr/bin/env bash
# Download the public default skins from the Winamp Skin Museum.
#
# Skins are copyrighted by their authors and not committed to this repo, so a
# fresh clone has none. This fetches the two public defaults the app ships with:
#   base-2.91.wsz               (Winamp 2 style — the default skin)
#   Winamp3_Classified_v5.5.wsz (Winamp 3 style — alternate, 's' to hot-swap)
#
# Idempotent: skips files already present, verifies each download's MD5.
#
# Usage:
#   scripts/fetch-skins.sh [DEST_DIR]   (default: skins)
set -euo pipefail

cd "$(dirname "$(readlink -f "$0")")/.."

dest="${1:-skins}"

# Museum serves raw archives at https://r2.webampskins.org/skins/<md5>.wsz.
base_url="https://r2.webampskins.org/skins"

# "filename md5" pairs.
skins=(
    "base-2.91.wsz 5e4f10275dcb1fb211d4a8b4f1bda236"
    "Winamp3_Classified_v5.5.wsz cd251187a5e6ff54ce938d26f1f2de02"
)

mkdir -p "$dest"

for entry in "${skins[@]}"; do
    read -r name md5 <<<"$entry"
    out="$dest/$name"

    if [[ -f "$out" ]]; then
        echo ">> $name already present — skipping"
        continue
    fi

    echo ">> fetching $name"
    curl -fSL --retry 3 -o "$out" "$base_url/$md5.wsz"

    got="$(md5sum "$out" | cut -d' ' -f1)"
    if [[ "$got" != "$md5" ]]; then
        rm -f "$out"
        echo "error: $name checksum mismatch (got $got, want $md5)" >&2
        exit 1
    fi
    echo "   ok ($md5)"
done

echo
echo "skins in $dest/:"
ls -1 "$dest"/*.wsz 2>/dev/null || true
