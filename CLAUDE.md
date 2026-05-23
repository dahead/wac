# CLAUDE.md

This file provides guidance to Claude Code (claude.ai/code) when working with code in this repository.

## Project status

This is a **greenfield project**. As of writing, the repo contains only `PLAN.md` and an empty git history (no commits, no `Cargo.toml`, no source). Everything below describes the *intended* design from `PLAN.md`; treat it as the spec to build toward, not as existing code. The first task is scaffolding the cargo workspace.

## Development phases

Work is organized into named phases tracked in `ROADMAP.md`: **Bootstrap → Canvas → Unpack → Facade → Playback → Tone → Tracklist → Spectrum → Pipeline → Burnish**. Use these codenames when referring to work scope. Check `ROADMAP.md` for each phase's exit criterion and dependencies before starting.

## What this is

A Linux-native, Wayland-first **Winamp 2.x clone**: an MP3 player that loads classic `.wsz` skins and reproduces Winamp's frameless skinned UI, EQ, playlist, and visualizer.

Stack: **Rust · winit · wgpu · symphonia · cpal · rustfft**. Other key deps: `image`, `zip`, `libloading`, `tracing`.

## Intended architecture (cargo workspace)

Five crates, each owning one concern. The data flow runs skin → render and audio → render (for the visualizer):

- **`app/`** — winit event loop and glue. Owns the windows, wires skin button hits to audio commands, manages edge-snapping between windows.
- **`skin/`** — `.wsz` parsing. Unzips the archive, decodes the BMPs (`image`), parses `region.txt` / `pledit.txt` / `viscolor.txt`, builds a sprite atlas.
- **`render/`** — wgpu pipeline and sprite batcher. Sprite-blit rendering; the source of the per-frame draw.
- **`audio/`** — `symphonia` decodes MP3 → ring buffer → `cpal` output. Hosts the 10-band biquad EQ and the FFT/PCM tap that feeds the visualizer. Runs on the audio thread.
- **`dsp/`** — `DspPlugin` trait (`process(&mut [f32], sample_rate)`), a `libloading` loader for `.so` files in `~/.config/wac/plugins/`, and built-in reference plugins (gain, reverb). Plugins insert into the audio chain **post-EQ**.

### Architectural rules that span crates

- **Audio chain order**: decode → ring buffer → EQ → DSP plugins → cpal output. The visualizer tap reads PCM from this chain; keep DSP plugins after the EQ.
- **The window region is the skin.** Windows are `with_decorations(false) + with_transparent(true)`; transparent pixels outside the `region.txt` polygon shape the window. Hit-testing is polygon-based against the same region, not rectangular.
- **Window dragging** uses `winit`'s `Window::drag_window()`, not manual position math.

### Wayland constraints (non-obvious, easy to get wrong)

- **No absolute window positioning.** Wayland forbids it. Position the EQ/playlist windows relative to the main window via `xdg-positioner` — do not try to set global coordinates.
- **Window edge-snapping is deprioritized / out of scope for now.** It depends on querying and setting global window coordinates, which Wayland does not allow — the same constraint as above. Don't invest in `snapUtils`-style snapping logic; treat the EQ/playlist windows as independently placed.
- The main window is frameless **275×116** (classic Winamp main-window size).
- Test on **Mutter, KWin, and Sway** — compositor behavior around transparency, frameless windows, and positioning differs.

## Commands

No `Cargo.toml` exists yet, so these are the standard cargo commands that will apply once the workspace is scaffolded:

```bash
cargo build                      # build all workspace crates
cargo run -p app                 # run the player (entry point lives in app/)
cargo test                       # run all tests
cargo test -p skin <name>        # run a single test by name in one crate
cargo clippy --all-targets       # lint
cargo fmt                        # format
```

## Out of scope (v1)

Modern `.wal` skins, streaming, and non-MP3 formats. Don't add these without explicit direction.

## References for skin-format work

- **Webamp** source (https://github.com/captbaritone/webamp) — the most accurate reference for `.wsz` skin-format quirks. All under `packages/webamp/js/`:
  - `skinParser.js`, `skinParserUtils.ts` — `.wsz` parsing entry points.
  - `skinSprites.ts` — the authoritative sprite coordinate tables (which pixel rects map to which UI element in each BMP). Port these directly.
  - `regionParser.ts` — `region.txt` polygon parsing for window-shaping/hit-testing.
  - (`snapUtils.ts` exists for window edge-snapping, but snapping is deprioritized on Wayland — see Wayland constraints above.)
- **Winamp Skin Museum** — corpus of real skins to test the loader against.

### Test skins

`skins/` holds 6 real `.wsz` files used as the loader's test corpus. They deliberately span the format's quirks: inconsistent filename casing (`MAIN.BMP` vs `Main.bmp` vs `main.bmp`), some archives nest assets in a subfolder (`hitachi_v11e.wsz`), and some omit optional files entirely (`3_Micron2winamp.wsz` has no `region.txt` or cursors). The **Unpack** loader must be case-insensitive, resolve files by basename, and fall back gracefully when assets are missing.
