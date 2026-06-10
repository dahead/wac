#!/usr/bin/env bash
# Build wac (release) and the example DSP plugin.
#
# Usage: scripts/build.sh [--debug]
set -euo pipefail

cd "$(dirname "$(readlink -f "$0")")/.."

profile="release"
flag="--release"
if [[ "${1:-}" == "--debug" ]]; then
    profile="debug"
    flag=""
fi

# Toolchain / system-dependency checks.
command -v cargo >/dev/null || {
    echo "error: cargo not found — install Rust (https://rustup.rs)" >&2
    exit 1
}
if ! command -v pkg-config >/dev/null; then
    echo "warning: pkg-config not found — the 'audio' crate links ALSA via" >&2
    echo "         cpal/alsa-sys and needs it. On Arch: sudo pacman -S pkgconf alsa-lib" >&2
fi

echo ">> building workspace ($profile)…"
# Workspace build includes the cdylib example plugin.
cargo build $flag --workspace

echo
echo "built:"
echo "  binary:      target/$profile/wac"
echo "  dsp plugin:  target/$profile/libwac_plugin_tremolo.so"
echo "  vis plugin:  target/$profile/libavs.so"
echo
echo "To load the visualizer, copy libavs.so into ~/.config/wac/vis/:"
echo "  mkdir -p ~/.config/wac/vis && cp target/$profile/libavs.so ~/.config/wac/vis/"
echo
echo "AVS presets live in avs/presets/ (committed). They self-seed into"
echo "~/.config/wac/vis/avs/presets/ on first run; regenerate them after editing"
echo "avs/src/builtin_presets.rs with:  cargo run -p avs --example gen_presets"
