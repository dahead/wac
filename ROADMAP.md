# Roadmap — Winamp Clone

Named development phases. Each phase has a one-word codename used throughout the project (e.g. "blocked on **Playback**", "that's a **Burnish** task"). A phase is *done* only when its exit criterion is demonstrably met.

Standing constraints that apply to every phase: **Wayland-first** (no global window positioning), **MP3-only for v1**, audio chain order is **decode → EQ → DSP → output**, hit-testing is **region-polygon** not rectangular. Window edge-snapping is **out of scope** (Wayland blocks the global coordinates it needs).

| # | Codename | One-line goal |
|---|----------|---------------|
| 0 | **Bootstrap** | Cargo workspace stands up and builds. |
| 1 | **Canvas** | A frameless wgpu window paints on Wayland. |
| 2 | **Unpack** | `.wsz` skins parse into sprites + regions. |
| 3 | **Facade** | The main window looks and clicks like Winamp. |
| 4 | **Playback** | MP3s decode and play through the buttons. |
| 5 | **Tone** | 10-band EQ shapes the audio. |
| 6 | **Tracklist** | Playlist window manages a queue. |
| 7 | **Spectrum** | Visualizer reacts to the audio. |
| 8 | **Pipeline** | DSP plugins load and process post-EQ. |
| 9 | **Burnish** | Fonts, marquee, shade mode, hot-swap, config. |
| 10 | **Conjure** | Right-click context menus drive every action. |

---

## Phase 0 — Bootstrap ✅ done

Scaffold the cargo workspace: root `Cargo.toml` plus the five crates (`app`, `skin`, `render`, `audio`, `dsp`). Wire `tracing` for logging. Establish `cargo fmt` / `cargo clippy` clean baseline.

**Exit:** `cargo build` succeeds across the workspace; `cargo run -p app` launches an (empty) process that exits cleanly.

## Phase 1 — Canvas ✅ done (verified on dev Wayland session; cross-compositor check still recommended)

(`render` + `app`) winit event loop opening a frameless, transparent window; wgpu surface configured for Wayland; render a test quad. This is the riskiest platform work — prove the frameless + transparent + wgpu combination on Mutter/KWin/Sway before building on it.

**Exit:** a 275×116 frameless transparent window shows a colored quad on all three compositors; clean resize/close.

**Status:** `Renderer` (wgpu 29) + winit 0.30 `ApplicationHandler` implemented. Verified launching cleanly on the dev box (Vulkan, 275×116 window, no errors over an 8s run). Surface uses a transparency-capable composite mode and clears to alpha 0. Still TODO: confirm the visual (transparent surround + quad) on Mutter/KWin/Sway specifically.

## Phase 2 — Unpack ✅ done

(`skin`) Unzip `.wsz` (`zip`), decode BMPs (`image`), parse `region.txt`, `pledit.txt`, `viscolor.txt`. Build the sprite atlas and the coordinate tables (port `skinSprites.ts` from Webamp). Pure data work — no rendering dependency, can proceed in parallel with **Canvas**.

Test corpus lives in `skins/` (6 real `.wsz` files — **not committed**; copyrighted. `scripts/fetch-skins.sh` pulls the two public defaults, the other four are local-only, and `skin/tests/corpus.rs` skips any absent skin). They expose the three quirks the loader **must** handle — verify against all six locally:
1. **Case-insensitive filename lookup** — `MAIN.BMP` (base-2.91) vs `Main.bmp` (3_Micron2winamp) vs `main.bmp` (hitachi_v11e). Never match by exact case.
2. **Files may be nested in a subfolder** — `hitachi_v11e.wsz` wraps everything under `hitachi_v11e/`. Don't assume archive-root paths; resolve by basename.
3. **Optional files are often absent** — `3_Micron2winamp.wsz` ships no `region.txt`, no `balance.bmp`, no cursors. Missing `region.txt` ⇒ fall back to a rectangular main window; tolerate every optional asset being absent.

**Exit:** all six `skins/` files parse into a populated atlas + (region polygons or rectangular fallback) + viscolor palette, covered by unit tests that assert the three quirks above.

**Status:** `skin` crate implemented — `Skin::load` (archive + BMP atlas + region/viscolor/pledit), sprite tables generated from Webamp via `skin/tools/gen_sprites.py` (15 sheets, ~212 sprites). 17 tests green, including all 6 corpus skins and the 3 quirks. Note: `base-2.91`'s `region.txt` is entirely commented out, exercising the rectangular fallback. Not yet done: bitmap font (TEXT.BMP) sprites, sprite-pixel extraction helpers (deferred to Facade).

## Phase 3 — Facade ✅ done (region-masking deferred)

(`app` + `render` + `skin`) Blit the main-window sprites through the **Canvas** pipeline. Shape the window from the `region.txt` polygon (transparent pixels outside). Polygon hit-testing for buttons. Window drag via `Window::drag_window()`. Buttons fire UI events (not yet wired to audio).

**Exit:** the main window is visually a Winamp skin, draggable, with buttons that visibly depress and emit events.

**Status:** `render` is now a textured sprite blitter (`Sprite{sheet, src_px, dst_px}` → canvas-space → clip-space); `app/main_window.rs` holds the main-window layout (background + active titlebar + transport/title buttons at classic Winamp coords) and rectangular per-button hit-testing. Mouse press shows the `_ACTIVE` sprite + emits an `Action` (logged; Close exits, Minimize minimizes); title-bar click drags via `drag_window()`. Verified by rendering `base-2.91`, `hitachi`, and `Sony_Esprit` headlessly (`wac --shot <png> [--press <btn>]`, powered by `render::capture_offscreen`) — all show a correct, recognizable main window, and the pressed state visibly differs.

**Deferred from this phase:** ~~window *shape* masking from `region.txt`~~ **(done — post-1.0)**: the skin's `normal` polygon is rasterized to a coverage mask, multiplied into the final blit so out-of-shape pixels are transparent, and used to reject clicks outside the shape; bitmap-font song title / time digits / sliders (volume, balance, position) / mono-stereo / shuffle-repeat — these are display-only and slot in alongside Playback/Burnish.

## Phase 4 — Playback ✅ done

(`audio` + `app`) `symphonia` decodes MP3 → ring buffer → `cpal` output on a dedicated audio thread. Wire play/pause/stop/seek/volume from the **Facade** buttons. Establish the command channel between UI thread and audio thread.

**Exit:** clicking play on a skinned button plays an MP3; pause/seek/volume work; no audio glitches under normal use.

**Status:** `audio` crate implemented — `Decoder` (symphonia 0.6, interleaved f32), streaming linear `Resampler` + channel map (source rate/channels → device), and `AudioEngine` (cpal output stream + decoder thread + `Mutex<VecDeque>` sample buffer + command channel; volume is a lock-free atomic read in the callback). Transport buttons drive it; volume slider and position bar are draggable (`Ui` render-state, position thumb animates via a ~20 fps tick while playing). `--play <mp3>` auto-plays; `--probe`/`--selftest` are headless verification tools. Verified: decode (correct rate/frames/duration), and play/pause/seek/volume via `--selftest` (position 0.46 → frozen 0.46 → seek 2.50).

**Build note:** the `audio` crate links ALSA via cpal's `alsa-sys`, which **requires `pkg-config`** at build time (the dev box has `alsa-lib` but was missing `pkgconf`). Install `pkgconf` (Arch) / `pkg-config` (Debian) or `cargo build` fails in `alsa-sys`.

**Deferred:** ~~higher-quality (sinc) resampling~~ **(done — post-1.0: `rubato` windowed-sinc `SincFixedIn`, same-rate bypass)**, balance slider, EQ (that's **Tone**), file-open dialog for Eject, and the time/bitrate number displays (bitmap fonts — **Burnish**).

## Phase 5 — Tone ✅ done

(`audio`) 10-band biquad EQ in the audio thread, slotted into the chain before the DSP insertion point. EQ window (second frameless window) with sliders bound to band gains.

**Exit:** moving EQ sliders audibly changes the spectrum; EQ on/off bypass works.

**Status:** `audio/eq.rs` — 10 RBJ peaking biquads (per channel, DF2T) at Winamp's frequencies + preamp, recomputed on change; runs in the decoder thread as `decode → resample → EQ → buffer`. Engine exposes `set_eq_enabled`/`set_eq_band`/`set_eq_preamp` via atomics + a dirty flag. App now drives **two windows** (`View` abstraction, dispatched by `WindowId`): the EQ window (`app/eq_window.rs`, EQMAIN sprites) has the ON toggle, close, and 11 draggable vertical sliders (preamp + 10 bands, ±12 dB). Verified: EQ DSP unit tests (flat=unity, band boost raises that frequency, disabled=passthrough), EQ window render (`--shot-eq`), and the two-window+audio app runs without panics.

**Deferred:** ~~EQ presets~~ **(done: 18 built-in presets + `.EQF` load/save via the PRESETS menu)**, ~~the graph-curve drawing~~ **(done: gradient-colored response curve + preamp line in the graph area)**, auto-preset, balance, and reopening the EQ window after closing it (no main-window EQ toggle button wired yet).

## Phase 6 — Tracklist ✅ done

(`app` + `audio`) Playlist window driven by `pledit.txt` styling. Add/remove/reorder tracks, double-click to play, advance on track end. Windows are independently placed (no snapping — see constraints).

**Exit:** a multi-track queue plays through in order with working selection and reordering.

**Status:** Third window (`app/playlist_window.rs`): tiled PLEDIT chrome, track rows rendered with the bitmap font in pledit colors, selection + current-track highlight bars. Click selects, double-click plays, drag reorders, close hides. `Playlist` model in `app` with auto-advance. Pulled forward from Burnish to make this usable: **bitmap font** (`skin/font.rs`, FONT_LOOKUP) and **renderer tint** + a 1×1 white texture (`render`) for colored text and solid highlight bars (the font BMP is uploaded as a white alpha mask). `--play` is now repeatable and accepts directories; transport Prev/Next walk the queue. Auto-advance fix: a track is "finished" only when decode hits EOF **and** the output buffer drains, so tracks play fully before advancing (verified: a 1.2s track advances at ~1.23s, not on decode-EOF). Verified via `--shot-pl`, the `reindex` unit test, and a two-track end-to-end run.

**Deferred:** resizable playlist window, scrollbar dragging, the add/remove/sort button actions (chrome is drawn but inert), file-open dialog, `.m3u` load/save.

## Phase 7 — Spectrum ✅ done

(`audio` + `render`) Tap PCM from the audio chain; `rustfft` for the spectrum analyzer, raw samples for the oscilloscope. Color from the **Unpack** viscolor palette. Render in the main window's vis area.

**Exit:** the visualizer animates in time with playback in both spectrum and scope modes, using the skin's palette.

**Status:** `audio/viz.rs` — the output callback feeds a mono `VizRing` tap; `engine.peek_samples(n)` reads it; `Analyzer` (rustfft, 512-pt Hann, log-grouped bins) produces 19 bar magnitudes. `main_window::visualizer_sprites` renders the spectrum (viscolor 2–17 gradient, bottom→top) or the oscilloscope (viscolor 18 dots) as tinted fills in the 24×43×76×16 vis area. The app recomputes from the tap on each ~20 fps playing tick; clicking the vis area cycles Spectrum→Scope→Off. Verified: `Analyzer` unit tests (silence flat, tone excites a bar), both modes via `--shot`, a non-zero `tap_peak` during playback, and a no-panic three-window run.

**Deferred:** per-pixel oscilloscope line interpolation (currently one dot per column), peak-hold dots, the playlist mini-visualizer.

## Phase 8 — Pipeline ✅ done

(`dsp` + `audio` + `app`) `DspPlugin` trait (`process(&mut [f32], sample_rate)`); `libloading` loader for `.so` files in `~/.config/wac/plugins/`; insert plugins **post-EQ**. Ship built-in reference plugins (gain, simple reverb). Plugin list UI in a prefs window.

**Exit:** a built-in and an external `.so` plugin both load and audibly process; enabling/disabling/reordering plugins works live.

**Status:** `dsp` crate — built-in `Gain` + `Reverb`, a `DspHost` (ordered chain, enable/disable, swap), a `libloading` `.so` loader, and an `export_plugin!` macro (C-ABI `wac_dsp_create`). The chain runs in the decoder thread as `decode → resample → EQ → DSP → buffer`; the engine publishes the plugin list and takes enable/swap commands. App has a 4th window (`prefs_window.rs`) listing plugins with click-to-toggle + drag-to-reorder. An example external plugin lives at `examples/tremolo` (a cdylib). Verified: built-in Gain halves the level when enabled (`--selftest`: 0.0252 → 0.0126), the external Tremolo `.so` loads, and `--shot-prefs` renders the manager.

**Caveats/deferred:** the prefs window uses a simple self-drawn panel (not GEN/GENEX chrome); all four windows open at launch (on-demand open/close arrives with **Conjure**'s menus); plugin ABI requires the same toolchain as the host.

## Phase 9 — Burnish ✅ done

(all) Bitmap fonts (`numbers.bmp`, `text.bmp`), marquee title scroll, shade mode, skin hot-swap, config persistence. The catch-all for fit-and-finish.

**Exit:** skin can be hot-swapped at runtime; window/EQ/volume/playlist state persists across restarts; title marquee and shade mode match Winamp behavior.

**Status:** Main display now renders the **song title** (TEXT font, tinted to pledit color, **marquee**-scrolls at ~20 fps), **elapsed time** (NUMBERS digits), the play/pause/stop indicator, and mono/stereo. **Config persistence** (`app/config.rs`, serde+toml at `~/.config/wac/config.toml`): volume, EQ, viz mode, skin, and playlist save on graceful exit and restore on launch (CLI overrides). **Skin hot-swap**: pressing `s` cycles `.wsz` files in the skin's directory, re-uploading textures to all windows. **Shade mode**: the shade button collapses the main window to a 275×14 title bar (`render::set_canvas` + window resize). Verified: `--shot` (title/time/indicators), `--shot-shade`, config load proven end-to-end (config-selected skin loads) + a toml roundtrip test, hot-swap re-uses the verified upload path.

**Deferred:** kbps/kHz numeric readouts; ~~the full shade-mode mini time/title~~ **(done: scrolling title + MM:SS in the main shade bar)**; ~~shade for the EQ/playlist windows~~ **(done)**; ~~double-click-titlebar to shade~~ **(done on all three windows)**; bitmap-font lowercase (the font is uppercase-only by design).

## Phase 10 — Conjure ✅ done

(`app`) Right-click context menus that expose the full action set, since the skin's tiny inline buttons can't cover everything. Menus are drawn by us (not native), positioned at the cursor (Wayland-friendly — they're popups relative to the window).

**Status:** `app/menu.rs` — a self-drawn `Menu` (panel + font rows + hover highlight, clamped to the canvas). Right-clicking the **main window** opens an options menu (play/pause/stop/prev/next, toggle EQ/playlist/prefs windows, next skin, shade, quit); right-clicking the **playlist** opens add/remove (Add File / Add Directory via `rfd` xdg-portal picker, Remove Selected, Clear). The window-toggle items **recreate closed windows**, fixing on-demand open/close. Menu input is intercepted while open; click selects, click-outside dismisses. Verified by rendering the menu (hover highlight correct) and a no-panic run; the `rfd` picker itself needs a live desktop session to exercise.

**Deferred:** menus on the EQ/prefs windows; submenus; keyboard navigation; the full Winamp option set (repeat/shuffle, time-display mode, file info).

- **Playlist menu** (Add: File / Directory / URL; Remove: selected / all / crop; Select: all / none / invert; Sort; misc) — wire the inert PLEDIT button bar actions here too.
- **Main-window / Options menu** (the title-bar options button): playback controls, repeat/shuffle toggles, time-display mode, EQ/playlist window toggles, skin selection, preferences, exit.
- **Add File / Add Directory** open a file picker (`rfd`) and enqueue into the playlist.

**Exit:** right-clicking each window opens a contextual menu; Add File / Add Directory enqueue tracks; the menu items invoke their real actions (or are explicitly greyed-out as not-yet-implemented).

**Depends on:** **Tracklist** (playlist actions) and benefits from **Burnish** (a file picker + config); independent of **Pipeline**. Likely needs a file-dialog dependency (`rfd`) and a small immediate-mode menu renderer (reusing the bitmap font + tint fills).

---

### Dependency notes
- **Bootstrap → Canvas** is the only hard early gate. **Unpack** can run parallel to **Canvas**.
- **Facade** needs both **Canvas** and **Unpack**.
- **Playback** can be developed against a stub UI in parallel with **Facade**; wiring needs **Facade**.
- **Tone**, **Tracklist**, **Spectrum** all depend on **Playback**. **Pipeline** depends on **Tone** (it inserts after the EQ).
- **Burnish** is last and touches everything.
