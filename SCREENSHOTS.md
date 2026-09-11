# Screenshots

All images are rendered by WAC itself via its headless `--shot*` modes (`--shot`,
`--shot-eq`, `--shot-pl`, `--shot-prefs`, `--shot-settings`, `--shot-shade`,
`--shot-eq-shade`), except the MilkDrop frames, which come from the `md2shot`
example. Skinned windows use the two bundled skins,
`cyber.wsz` and `wac.wsz`. To regenerate: `cargo run -p app --release -- skins/cyber.wsz --shot <png>` etc.

## Main window

The classic frameless 275×116 player: song-title marquee, time display, live
bitrate/sample-rate readout, spectrum visualizer with peak-hold, transport,
volume/balance sliders, seek bar, and the shuffle/repeat/EQ/PL toggles.

`cyber.wsz` (default skin):

![Main window, cyber skin](docs/screenshots/main.png)

`wac.wsz` (the second bundled skin):

![Main window, wac skin](docs/screenshots/main-wac-skin.png)

### Shade mode

Double-click the title bar (or use the shade button) to collapse the player to a
14-pixel bar with a mini transport and seek bar:

![Main window shade mode](docs/screenshots/main-shade.png)

## Equalizer

Preamp + 10 bands (±12 dB), ON/AUTO toggles, the PRESETS menu, and the
response-curve graph (drawable with the mouse):

![Equalizer window](docs/screenshots/eq.png)

The EQ's shade mode keeps mini volume and balance sliders:

![Equalizer shade mode](docs/screenshots/eq-shade.png)

## Playlist editor

Multi-selection, drag-to-reorder, per-track durations and total time, the
ADD/REM/SEL/MISC/LIST flyout menus (ADD shown open), and the bottom-right mini
transport:

![Playlist window](docs/screenshots/playlist.png)

The playlist is drag-resizable from its bottom-right corner; the skin chrome
tiles to any size:

![Playlist window, resized](docs/screenshots/playlist-resized.png)

## DSP plugins panel

The effect chain (~16 built-ins, all shipped disabled) with per-effect `−`/`+`
parameter steppers:

![DSP plugins window](docs/screenshots/dsp-prefs.png)

## Settings panel

The non-skinned settings panel: volume, EQ, ReplayGain + preamp, crossfade and
fade lengths, output buffer, the output device and whether the raw sound cards
are offered alongside it, title format, window snap, enqueue default, single
instance, shuffle/repeat, visualizer mode and plugin, time display, double size,
skin, and a shortcut to the DSP panel:

![Settings panel](docs/screenshots/settings.png)

## MilkDrop visualizer

Two of the bundled `.milk` presets, rendered on the GPU pipeline
(`cargo run -p milkdrop --example md2shot`). *wac – shader glow* is a
MilkDrop 2 preset — its HLSL warp/composite shaders run through WAC's
HLSL→WGSL translator:

![MilkDrop preset: wac - shader glow](docs/screenshots/milkdrop-shader-glow.png)

![MilkDrop preset: wac - tunnel](docs/screenshots/milkdrop-tunnel.png)
