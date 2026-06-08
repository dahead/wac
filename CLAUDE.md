# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project status

Feature-complete v1: **all 10 roadmap phases done** (Bootstrap → Conjure), plus post-1.0 polish. The app loads a `.wsz` skin and runs **five windows** — main, EQ, playlist, a DSP-plugins prefs panel, and a non-skinned **settings panel** (`settings_window.rs`, a plain dark panel of toggle/cycle rows) — via a `View` abstraction dispatched by `WindowId`. It decodes **MP3, FLAC, Ogg/Vorbis, MP4/AAC/ALAC, WAV, and AIFF** (symphonia) through `decode → resample → EQ → DSP → output`, reads title/artist/album **metadata tags** (ID3v1/v2, Vorbis comments, MP4 atoms — read-only, never written; tracks show as "Artist – Title" with a filename fallback), and runs a multi-track auto-advancing playlist (**multi-selection** via ctrl/shift-click, drag-to-reorder, sort/crop, REM/SEL/MISC/LIST menus, `.m3u` save/load, per-track durations + total time, **drag-resizable** window, mouse-wheel scroll, working bottom-right mini transport). Other features: a visualizer (spectrum + oscilloscope), a DSP plugin host (~16 built-in effects: gain, bass/treble, overdrive, bitcrusher, echo, chorus, flanger, phaser, reverb, compressor, limiter, noise gate, stereo widener, vocal remover, mono — plus external `.so` plugins from `~/.config/wac/plugins/`), a bitmap-font main display (song-title marquee + time elapsed/remaining toggle + live kbps/kHz + indicators), shuffle/repeat/EQ/PL toggle buttons (with depressed states), keyboard shortcuts, **double-size mode** (`Ctrl+D` renders every window at 2×), shade mode, skin hot-swap (`s` key), config persistence (`~/.config/wac/config.toml`), and **GUI-button-driven menus** (the main Options button drops a text menu; playlist ADD/REM/SEL/MISC/LIST buttons open flyouts — *not* right-click). `cargo run -p app` (defaults to `skins/base-2.91.wsz` — skins aren't committed, fetch them first with `scripts/fetch-skins.sh`); `--play <file|dir>` (repeatable) populates the queue and auto-plays; saved state restores on launch. `render` does tinted textured sprites; `skin` has a bitmap-font module; `dsp` has the host + `export_plugin!` macro (example in `examples/tremolo`). Toolchain is stable Rust (1.95, edition 2024). Per-phase status is in `ROADMAP.md`; the original milestone sketch is `PLAN.md`. The former deferrals — region-shape masking (skin `region.txt` polygon → coverage mask → masked blit + hit-rejection), sinc resampling (`rubato` windowed-sinc), EQ presets (`.EQF` load/save) + response-curve graph, the full shade mini-display, and multi-format decoding — are all **done** (post-1.0). The app also has a **Windows build** (native `cargo build` on Windows; `%APPDATA%\wac` config/`.dll` plugins; `scripts/build.ps1` + `scripts/package.ps1`).

### Build requirement (Linux)

The `audio` crate links ALSA through cpal's `alsa-sys`, which needs **`pkg-config`** plus the ALSA dev library at build time. On Arch: `sudo pacman -S pkgconf alsa-lib`. Without `pkg-config`, `cargo build` fails in `alsa-sys` (not a code error). Windows builds via WASAPI need neither ALSA nor `pkg-config`.

### Debug/verification tools

The `wac` binary has headless modes used to verify changes without a window/ears:
- `--shot <png> [--press <button>]` — render one main-window frame to a PNG (compositing/press-state check).
- `--shot-eq <png>` — render one EQ-window frame to a PNG (with a sample gain curve).
- `--shot-pl <png>` — render one playlist-window frame to a PNG (with sample tracks).
- `--shot-prefs <png>` — render one DSP-plugins prefs-window frame to a PNG.
- `--shot-settings <png>` — render the non-skinned settings panel to a PNG.
- `--shot-shade <png>` — render the collapsed main shade-mode title bar (mini transport + seek bar) to a PNG.
- `--shot-eq-shade <png>` — render the collapsed EQ shade-mode bar (mini volume/balance sliders) to a PNG.
- `--shot-pl` honors `WAC_PL_W`/`WAC_PL_H` (resized chrome tiling); `--shot` honors `WAC_TIME_NEG` (remaining-time minus).
- `--probe <file>` — decode a file and log rate/channels/frames/duration/peak (no audio device).
- `--selftest <file>` — exercise play/pause/seek/volume on the real engine and log positions.

Runtime keys: **`s`** cycles skins (hot-swap); **`Ctrl+D`** toggles double size; the shade button collapses the main window.

## Development phases

Work is organized into named phases tracked in `ROADMAP.md`: **Bootstrap → Canvas → Unpack → Facade → Playback → Tone → Tracklist → Spectrum → Pipeline → Burnish → Conjure**. Use these codenames when referring to work scope. Check `ROADMAP.md` for each phase's exit criterion and dependencies before starting.

## What this is

A Linux-native, Wayland-first **Winamp 2.x clone**: an audio player that loads classic `.wsz` skins and reproduces Winamp's frameless skinned UI, EQ, playlist, and visualizer.

Stack: **Rust · winit · wgpu · symphonia · cpal · rustfft**. Other key deps: `image`, `zip`, `libloading`, `tracing`.

## Architecture (cargo workspace)

Six members — five concern-owning crates plus the `examples/tremolo` reference plugin. The data flow runs skin → render and audio → render (for the visualizer):

- **`app/`** — winit event loop and glue. Owns the windows (one module per window: `main_window`, `eq_window`, `playlist_window`, `prefs_window`, `settings_window`), the `menu`/`config`/`eqf` helpers, wires skin button hits to audio commands.
- **`skin/`** — `.wsz` parsing. Unzips the archive (`archive.rs`), decodes the BMPs (`image`), parses `region.txt` / `pledit.txt` / `viscolor.txt` (`region.rs`/`pledit.rs`/`viscolor.rs`/`ini.rs`), builds a sprite atlas (`sprites.rs`), and exposes the bitmap font (`font.rs`).
- **`render/`** — wgpu pipeline and sprite batcher. Tinted sprite-blit rendering; the source of the per-frame draw and of `capture_offscreen` (powers the `--shot*` tools).
- **`audio/`** — `symphonia` decodes → ring buffer → `cpal` output. Hosts the 10-band biquad EQ (`eq.rs`), the resampler (`resample.rs`), the decoder (`decode.rs`), and the FFT/PCM tap that feeds the visualizer (`viz.rs`). Runs on the audio thread.
- **`dsp/`** — `DspPlugin` trait (`process(&mut [f32], sample_rate, channels)` — interleaved/channel-aware; plus `params()`/`set_param()` returning/setting `Param` descriptors that the prefs window renders as `−`/`+` steppers), a `libloading` loader for `.so`/`.dll` files, and ~16 built-in plugins across `builtin.rs` (gain, reverb), `tone.rs` (bitcrusher, overdrive, bass/treble shelves via `biquad.rs`), `modulation.rs` (echo, chorus, flanger, phaser), `dynamics.rs` (limiter, compressor, noise gate), and `stereo.rs` (widener, vocal remover, mono). All ship disabled. Param state is mirrored into `audio`'s `shared.dsp_params` synchronously (UI reads it immediately; the audio thread applies it). Plugins insert into the audio chain **post-EQ**.

### Architectural rules that span crates

- **Audio chain order**: decode → resample → EQ → DSP plugins → cpal output. The visualizer tap reads PCM from this chain; keep DSP plugins after the EQ.
- **The window region is the skin.** Windows are `with_decorations(false) + with_transparent(true)`; transparent pixels outside the `region.txt` polygon shape the window. Hit-testing is polygon-based against the same region, not rectangular (rectangular fallback when a skin ships no `region.txt`).
- **Window dragging** uses `winit`'s `Window::drag_window()`, not manual position math.

### Wayland constraints (non-obvious, easy to get wrong)

- **No absolute window positioning.** Wayland forbids it. Position the EQ/playlist windows relative to the main window via `xdg-positioner` — do not try to set global coordinates.
- **Window edge-snapping is out of scope.** It depends on querying and setting global window coordinates, which Wayland does not allow — the same constraint as above. Don't invest in snapping logic; treat the EQ/playlist windows as independently placed.
- The main window is frameless **275×116** (classic Winamp main-window size).
- **Compositor reality:** developed and run on **Hyprland**; live windowed rendering is verified there (and offscreen via `--shot`). Other compositors (Mutter/KWin/Sway, etc.) are **not yet verified** — the earlier "tested on Mutter/KWin/Sway" claim was false. Worth checking, since transparency/frameless/positioning behavior differs.
- **Tiling compositors:** the fixed windows (main/EQ/prefs/settings) declare a fixed size (winit non-resizable) so tilers like Hyprland float them. The **playlist is resizable**, so a tiler will tile it — expected. The renderer stretches the canvas to the surface, so a window-size↔canvas mismatch (e.g. playlist shade on a non-resizing tiled window) smears; that's why the playlist shade only visually collapses when the window actually resizes. Don't "fix" the float/tile behavior without asking — it's intentional.

## Commands

```bash
cargo build                      # build all workspace crates (or: make build for release)
cargo run -p app                 # run the player (binary is `wac`; entry point in app/)
cargo test                       # run all tests
cargo test -p skin               # test one crate (skin has the corpus tests)
cargo test -p skin <name>        # run a single test by name
cargo clippy --all-targets       # lint (workspace lints are enforced; keep it clean)
cargo fmt                        # format
make check                       # fmt + clippy + test in one shot
```

The sprite coordinate tables in `skin/src/sprites.rs` are **generated** — don't hand-edit. Regenerate via `skin/tools/gen_sprites.py` against Webamp's `skinSprites.ts`.

## Out of scope (v1)

Modern `.wal` skins and streaming. Don't add these without explicit direction.

## References for skin-format work

- **Webamp** source (https://github.com/captbaritone/webamp) — the most accurate reference for `.wsz` skin-format quirks. All under `packages/webamp/js/`:
  - `skinParser.js`, `skinParserUtils.ts` — `.wsz` parsing entry points.
  - `skinSprites.ts` — the authoritative sprite coordinate tables (which pixel rects map to which UI element in each BMP). Port these directly.
  - `regionParser.ts` — `region.txt` polygon parsing for window-shaping/hit-testing.
- **Winamp Skin Museum** (https://skins.webamp.org/) — corpus of real skins to test the loader against.

### Test skins

`skins/` holds real `.wsz` files used as the loader's test corpus. **They are not committed** — skins are copyrighted, so `.gitignore` excludes `skins/*.wsz`. `scripts/fetch-skins.sh` downloads only the two public defaults (`base-2.91.wsz`, `Winamp3_Classified_v5.5.wsz`) from the Webamp museum; the other four corpus skins (`3_Micron2winamp.wsz`, `hitachi_v11e.wsz`, `Sony_Esprit.wsz`, `Winamp5_Classified_v5.5.wsz`) are local-only. `skin/tests/corpus.rs` **skips any skin not on disk**, so a fresh clone (two skins) stays green while a full local corpus exercises everything. The corpus deliberately spans the format's quirks: inconsistent filename casing (`MAIN.BMP` vs `Main.bmp` vs `main.bmp`), some archives nest assets in a subfolder (`hitachi_v11e.wsz`), and some omit optional files entirely (`3_Micron2winamp.wsz` has no `region.txt` or cursors; `base-2.91`'s `region.txt` is entirely commented out). The **Unpack** loader must be case-insensitive, resolve files by basename, and fall back gracefully (rectangular window) when assets are missing.
