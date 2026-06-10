#!/usr/bin/env bash
# Remove a wac install. Mirrors scripts/install.sh.
#
#   PREFIX=/usr/local sudo scripts/uninstall.sh   # system
#   scripts/uninstall.sh                          # per-user (~/.local)
set -euo pipefail

PREFIX="${PREFIX:-$HOME/.local}"
apps_dir="$PREFIX/share/applications"
plugin_dir="${XDG_CONFIG_HOME:-$HOME/.config}/wac/plugins"
vis_dir="${XDG_CONFIG_HOME:-$HOME/.config}/wac/vis"

rm -fv "$PREFIX/bin/wac"
rm -rfv "$PREFIX/share/wac"
rm -fv "$apps_dir/wac.desktop"
rm -fv "$plugin_dir/libwac_plugin_tremolo.so"
rm -fv "$vis_dir/libavs.so"

command -v update-desktop-database >/dev/null && \
    update-desktop-database "$apps_dir" 2>/dev/null || true

echo "uninstalled (config at ${XDG_CONFIG_HOME:-$HOME/.config}/wac left intact)"
