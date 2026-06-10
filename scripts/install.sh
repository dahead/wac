#!/usr/bin/env bash
# Install wac: binary, bundled skins, a desktop launcher, and the example plugin.
#
# Defaults to a per-user install under ~/.local (no root). For a system install:
#   sudo PREFIX=/usr/local scripts/install.sh
#
# Honors:
#   PREFIX        install prefix              (default: ~/.local)
#   PROFILE       release|debug               (default: release)
#   NO_PLUGIN=1   skip installing the example DSP plugin
#   NO_VIS=1      skip installing the AVS visualizer plugin
#   NO_PRESETS=1  skip installing the bundled AVS presets
set -euo pipefail

cd "$(dirname "$(readlink -f "$0")")/.."

PREFIX="${PREFIX:-$HOME/.local}"
PROFILE="${PROFILE:-release}"

bin_dir="$PREFIX/bin"
data_dir="$PREFIX/share/wac"
apps_dir="$PREFIX/share/applications"
plugin_dir="${XDG_CONFIG_HOME:-$HOME/.config}/wac/plugins"
vis_dir="${XDG_CONFIG_HOME:-$HOME/.config}/wac/vis"
presets_dir="$vis_dir/avs/presets"

binary="target/$PROFILE/wac"
plugin="target/$PROFILE/libwac_plugin_tremolo.so"
vis="target/$PROFILE/libavs.so"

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

# Example DSP plugin (optional).
if [[ "${NO_PLUGIN:-}" != "1" && -f "$plugin" ]]; then
    install -Dm755 "$plugin" "$plugin_dir/libwac_plugin_tremolo.so"
fi

# AVS visualizer plugin (optional) — into the vis-plugin dir the app loads from.
if [[ "${NO_VIS:-}" != "1" && -f "$vis" ]]; then
    install -Dm755 "$vis" "$vis_dir/libavs.so"
fi

# Bundled AVS presets (optional). The app self-seeds these on first run too;
# installing them up front means they're present even before the first launch.
if [[ "${NO_PRESETS:-}" != "1" ]] && compgen -G 'avs/presets/*.avs' >/dev/null; then
    install -d "$presets_dir"
    install -Dm644 avs/presets/*.avs -t "$presets_dir"
fi

# Refresh the application database (best-effort).
command -v update-desktop-database >/dev/null && \
    update-desktop-database "$apps_dir" 2>/dev/null || true

echo
echo "installed:"
echo "  $bin_dir/wac"
echo "  $data_dir/skins/ (${#public_skins[@]} skins)"
echo "  $apps_dir/wac.desktop"
[[ "${NO_PLUGIN:-}" != "1" && -f "$plugin" ]] && echo "  $plugin_dir/libwac_plugin_tremolo.so"
[[ "${NO_VIS:-}" != "1" && -f "$vis" ]] && echo "  $vis_dir/libavs.so"
[[ "${NO_PRESETS:-}" != "1" ]] && compgen -G 'avs/presets/*.avs' >/dev/null && \
    echo "  $presets_dir/ (AVS presets)"
echo
case ":$PATH:" in
    *":$bin_dir:"*) ;;
    *) echo "note: $bin_dir is not on your PATH — add it to run 'wac' directly." ;;
esac
