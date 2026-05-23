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
echo "  binary:  target/$profile/wac"
echo "  plugin:  target/$profile/libwac_plugin_tremolo.so"
