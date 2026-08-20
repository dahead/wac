#!/usr/bin/env bash
# Install wac: binary, bundled skins, a desktop launcher, and the visualizer
# plugins (AVS + MilkDrop) with their bundled presets.
#
# Defaults to a per-user install under ~/.local (no root). For a system install:
#   sudo PREFIX=/usr/local scripts/install.sh
#
# Honors:
#   PREFIX        install prefix              (default: ~/.local)
#   PROFILE       release|debug               (default: release)
#   NO_VIS=1      skip installing the visualizer plugins
#   NO_PRESETS=1  skip installing the bundled visualizer presets
set -euo pipefail

cd "$(dirname "$(readlink -f "$0")")/.."

PREFIX="${PREFIX:-$HOME/.local}"
PROFILE="${PROFILE:-release}"

bin_dir="$PREFIX/bin"
data_dir="$PREFIX/share/wac"
apps_dir="$PREFIX/share/applications"
vis_dir="${XDG_CONFIG_HOME:-$HOME/.config}/wac/vis"

binary="target/$PROFILE/wac"

# Visualizer plugins: <crate>:<preset extension>. Both ship as cdylibs loaded
# over vis-api, and both self-seed their presets on first run.
vis_plugins=("avs:.avs" "milkdrop:.milk")

[[ -x "$binary" ]] || {
    echo "error: $binary not found — run scripts/build.sh first" >&2
    exit 1
}

echo ">> installing to $PREFIX"

# Binary.
install -Dm755 "$binary" "$bin_dir/wac"

# Public skins (so the launcher has a default and 's'-key hot-swap finds siblings).
# Skins aren't committed; fetch the public defaults, then install only those — the
# user's other local skins in skins/ are not redistributed.
public_skins=(base-2.91.wsz Winamp3_Classified_v5.5.wsz)
scripts/fetch-skins.sh skins
install -d "$data_dir/skins"
for s in "${public_skins[@]}"; do
    install -Dm644 "skins/$s" -t "$data_dir/skins"
done
default_skin="$data_dir/skins/base-2.91.wsz"

# Desktop launcher — pass the installed skin path explicitly (wac's built-in
# default is relative to the working directory, which a menu launch lacks).
install -d "$apps_dir"
cat > "$apps_dir/wac.desktop" <<EOF
[Desktop Entry]
Type=Application
Name=wac
GenericName=Media Player
Comment=Wayland-native Winamp-skinned MP3 player
Exec=$bin_dir/wac "$default_skin"
Icon=multimedia-player
Terminal=false
Categories=AudioVideo;Audio;Player;
MimeType=audio/mpeg;
EOF

# Visualizer plugins (optional) — into the vis-plugin dir the app loads from,
# plus their bundled presets. The app self-seeds the presets on first run too;
# installing them up front means they're present even before the first launch.
installed_vis=()
installed_presets=()
for spec in "${vis_plugins[@]}"; do
    crate="${spec%%:*}"
    ext="${spec##*:}"
    lib="target/$PROFILE/lib$crate.so"

    if [[ "${NO_VIS:-}" != "1" && -f "$lib" ]]; then
        install -Dm755 "$lib" "$vis_dir/lib$crate.so"
        installed_vis+=("$vis_dir/lib$crate.so")
    fi

    if [[ "${NO_PRESETS:-}" != "1" ]] && compgen -G "$crate/presets/*$ext" >/dev/null; then
        install -d "$vis_dir/$crate/presets"
        install -Dm644 "$crate"/presets/*"$ext" -t "$vis_dir/$crate/presets"
        installed_presets+=("$vis_dir/$crate/presets")
    fi
done

# Refresh the application database (best-effort).
command -v update-desktop-database >/dev/null && \
    update-desktop-database "$apps_dir" 2>/dev/null || true

echo
echo "installed:"
echo "  $bin_dir/wac"
echo "  $data_dir/skins/ (${#public_skins[@]} skins)"
echo "  $apps_dir/wac.desktop"
for f in "${installed_vis[@]+"${installed_vis[@]}"}"; do echo "  $f"; done
for d in "${installed_presets[@]+"${installed_presets[@]}"}"; do echo "  $d/ (presets)"; done
echo
case ":$PATH:" in
    *":$bin_dir:"*) ;;
    *) echo "note: $bin_dir is not on your PATH — add it to run 'wac' directly." ;;
esac
