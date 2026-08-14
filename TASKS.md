# Open tasks

Consolidated backlog (replaces the old `TODO.md`, `TODO_NEXT.md`, and the
`ROADMAP.md` loose-ends). The app is feature-complete and ships; everything here
is polish, fidelity, or platform follow-up.

## Known issues

- ~~Playlist flyout menus render as black boxes; resized playlist's bottom bar
  smears; `:` renders as a `C` in times.~~ Fixed (2026-08-14): all three were
  art defects in the two bundled skins, not renderer bugs (reported from
  Windows but identical on Linux; `base-2.91.wsz` rendered correctly). Both
  `cyber.wsz` and `wac.wsz` shipped a `PLEDIT.BMP` with the 30 flyout-button
  cells left black and with title-bar art overlapping the bottom-tile slot at
  (179,0,25,38), and a `TEXT.BMP` missing the ellipsis glyph so the whole
  punctuation row sat one cell left (`:` sampled the `(` art). The skins now
  carry drawn flyout buttons (styled from their `pledit.txt` mbBG/mbFG/Current
  colors), a rebuilt bottom tile, and the corrected font row; verified via
  `--shot-pl` on Linux and on the Windows VM (DX12). The `dist/` archives
  still bundle the pre-fix skins until the next packaging pass.
- ~~`.m3u` playlists do not survive crossing platforms.~~ Fixed (2026-08-14):
  the format moved to `app/src/m3u.rs` (pure `render`/`parse` beside `eqf.rs`,
  unit-tested without the `rfd` dialogs). Saves now use paths relative to the
  playlist file when the track sits under it, so a list travelling with its
  music works on any machine or OS; loads recognise absolute paths in either
  platform's form and convert Winamp's `\` separators. 8 tests, green on Linux
  and Windows. Still unexercised through the GUI dialogs on Windows.
- **Snap/dock: initial layout docks the wrong window.** On first start the
  playlist comes up docked to the main window but the EQ does not, where
  Winamp docks both. Seen on Windows 2026-08-14.
- **Snap/dock: the playlist will not undock.** Once the playlist has snapped to
  the main window, dragging it away does not release it. Seen on Windows
  2026-08-14; unverified whether Linux/X11 behaves the same (docking is inert
  under Wayland, so it cannot be reproduced there).
- **macOS: `Ctrl+D` double-size hotkey does nothing.** Works on Linux/Windows;
  the shortcut isn't picked up on macOS (toggling from the settings panel still
  works).
- **Some imported AVS presets render imperfectly.** Text renders through the
  built-in 8×8 bitmap font rather than the preset's Windows font, and
  Picture/AVI resolve their media files against the preset's own directory.
  The bundled presets (`avs/presets/`) are built only from fully-supported
  components. (All 24 built-in Movement modes — incl. slight fuzzify, blocky
  partial out, quadrant, 6-way kaleida — are ported bit-exactly, and
  Render/AVI is ported with a pure-Rust AVI demuxer + the classic codecs.)
  **SVP is out of scope by design** — it loads Sonique plugin DLLs (32-bit
  x86 Windows binaries called through a raw vtable), which cannot run in a
  64-bit process on any platform; the component parses and skips cleanly so
  the rest of the preset still renders.

## Platform follow-up

- **Windows: broad manual testing.** Partly done (2026-08-14, native build on a
  Proxmox Windows VM reachable over SSH). **Verified:** `cargo build` +
  `cargo test` (199 pass, 0 fail); every `--shot*` mode renders pixel-correct
  (incl. resized-playlist chrome tiling and `WAC_TIME_NEG`); `--probe` decodes
  identically to Linux; `--selftest` degrades cleanly to "no default output
  device" on a VM without audio; `scripts/build.ps1` and `scripts/package.ps1`
  (the latter surfaced and fixed a real `SHA256SUMS` line-joining bug); the zip
  stages both `.dll` vis plugins with their presets; `avs.dll`/`milkdrop.dll`
  load via `LoadLibrary` and report `wac_vis_abi_version = 2` with
  `wac_vis_create` present; MilkDrop's `md2shot` renders all five bundled
  presets plus a soft-cut blend frame on DX12 (MD2 HLSL→WGSL path included).
  WASAPI audio confirmed separately on real hardware.
  Also verified **live on the VM desktop** (launched into the interactive
  console session, screenshots captured back): all three skinned windows
  render frameless and region-shaped, docked exactly per the saved
  `main_pos`/`eq_pos`/`pl_pos` — so `set_outer_position` works on Windows;
  first run writes `%APPDATA%\wac\config.toml`; both vis plugins load in-app
  from `vis\` beside the binary and self-seed their presets into
  `%APPDATA%\wac\vis\{avs,milkdrop}\presets\`; the AVS and MilkDrop vis
  windows both open (`k`) with the configured plugin; 4 global media-key
  hotkeys register; and single-instance works — a second launch forwards its
  file over the named pipe and exits 0 while the primary enqueues it.
  Confirmed by hand at the machine: **skin hot-swap** (`s`, four clean swaps
  between `cyber.wsz` and `wac.wsz` — which also proves live keyboard input
  reaches the main window), **`Ctrl+D` double size**, and **MilkDrop rendering
  live**. (Both vis canvases render black on the *VM* only because it has no
  audio device — silence means no waveform, not a rendering fault.)
  Also confirmed by hand: **menus** (main Options + playlist flyouts), the
  **EQ**, the **playlist**, the **vis-window hotkeys** (Esc, next, …), and the
  remaining **keyboard shortcuts**. Snap/dock works apart from the two layout
  bugs now filed under Known issues.
  Also confirmed by hand: the **DSP plugins**, **ReplayGain**, **crossfade**,
  **title-format presets**, **both shade modes**, **playlist drag-resize**, and
  the **media keys actually driving playback**.
  **Still open:** **output-device selection**, which needs a machine with real
  audio hardware (the VM has none) — so it goes with the next laptop session.
  `.m3u` save/load has not been exercised through the GUI on Windows either;
  both paths go through `rfd` dialogs, so there is no headless way to reach
  them. Reading that code turned up the cross-platform path bug now filed
  under Known issues.
  With that, the Windows pass is effectively complete: everything except
  output-device selection has been verified on Windows.
- **Preset parity across platforms.** Every OS's archive ships the same
  in-house sets (5 `.milk`, 6 `.avs`). The ~550 classic MilkDrop presets are
  third-party copyrighted work fetched on demand, never committed — Linux and
  macOS use `scripts/fetch-presets.sh`, Windows now uses the new
  `scripts/fetch-presets.ps1` (verified: 557 presets, matching Linux exactly).
  **Decided (2026-08-14): never bundle the fetched packs** (that would mean
  redistributing other authors' presets); instead each release archive now
  ships its OS's downloader at the archive root (`fetch-presets.sh` in the
  Linux/macOS tarballs, `fetch-presets.ps1` in the Windows zip — the scripts
  default to the user config dir, so they run fine from the unpacked archive),
  and the INSTALL file explains it. Takes effect in the archives with the next
  packaging pass.
- **`install.sh` lags the packaging scripts.** It installs only the AVS vis
  plugin (no `libmilkdrop.so` + presets), and it fetches the two public museum
  skins instead of also installing the bundled `cyber.wsz`/`wac.wsz` — its
  "skins aren't committed" comment predates the bundled skins. Bring it to
  parity with `scripts/package.sh` (both vis plugins with their preset sets,
  bundled skins installed as the defaults). Found 2026-08-14 during a docs
  pass.
- **Windows install/uninstall scripts.** `scripts/install.ps1` /
  `uninstall.ps1` (Start-menu shortcut + deploy `avs.dll`/presets), to match the
  Linux `install.sh`/`uninstall.sh`. The release zip is portable (run in place),
  so this is convenience only.
- **macOS packaging parity.** `scripts/package.sh` is now OS-aware (`-macos`
  tarball, `.dylib` plugins); give macOS a proper app bundle / icon and verify
  the build end-to-end.

## AVS visualizer

- ~~Double-click → fullscreen.~~ Done: a double left-click in the vis window
  (any plugin) toggles borderless fullscreen; Esc leaves fullscreen first,
  then a second Esc closes the window.
- ~~Main-window preset menu.~~ Done: a "Vis Presets" entry in the main
  Options menu opens (or focuses) the vis window and toggles the plugin's own
  Tab preset picker — which scales to any preset count, unlike a flyout in
  the 116px window. `Menu::new` now auto-falls-back to the compact row height
  when a list wouldn't fit the canvas.
- ~~Engine fidelity.~~ Done: every portable component is implemented.
  Render/AVI was the last (pure-Rust RIFF/AVI demuxer + uncompressed
  DIB/RLE8/MS-Video-1/Cinepak decoders in `avs/src/avi/`, bit-exact against
  ffmpeg via `avs/examples/avidump.rs`; the effect mirrors `r_avi.cpp` —
  stretch, replace/additive/50-50/adapt-persist blends, ms speed throttle,
  clip resolved against the preset's dir). SVP is a clean parse-and-skip and
  permanently out of scope (32-bit x86 Sonique plugin DLLs — unloadable in a
  64-bit process on any platform). Earlier items: Dynamic Distance Modifier,
  Custom BPM, Text, Picture; bit-exact blend/blur/blitter rounding incl.
  Blur's round-up mode; the global render mode honored by all
  BLEND_LINE-family draw effects; Movement rebuilt as the original's static
  per-pixel `trans_tab` — all 24 built-in modes, custom EEL run per pixel,
  subpixel BLEND4, source-mapped translate.

## MilkDrop visualizer (new `milkdrop/` crate — phase 1 shipped)

Phase 1 (done): the `.milk` parser, the shared `eel` crate (extracted from
`avs/`), the warp/decay feedback core (per-vertex `per_pixel` EEL on a 32×24
mesh, bilinear resample), basic wave modes, inner/outer borders, `q1..q8`,
bass/mid/treb(+`_att`) levels, gamma composite, three bundled presets, preset
cycling (`←`/`→`/`r`). Remaining, roughly in fidelity-impact order:

- ~~Custom waves & shapes.~~ Done: `wavecode_N_*` / `shapecode_N_*` parsing
  (including the no-underscore `wave_0_init1=` code-line numbering and the
  backtick prefix), per-wave/shape EEL contexts with `t1..t8` captured after
  init, per-frame + per-point execution, the original's sample
  fetch/smoothing (480-sample waveform / 512-bin spectrum, two-pass
  smoothing, SmoothWave doubling), dots/thick/additive draw modes, and
  gouraud-shaded (optionally textured) n-gon shapes with borders and
  `instance`/`num_inst`. The former spectrum-scale approximation is gone:
  `fft.rs`/`sound.rs` port the original's fft.cpp + AnalyzeNewSound + the
  plugin-side `mysound` pass, so custom spectrum waves read the real
  `fSpectrum` floats and bass/mid/treb(+`_att`) are the original's
  `imm_rel`/`avg_rel` band levels.
- ~~Verify the warp transform against the MilkDrop source.~~ Done: diffed
  against vis_milk2's `milkdropfs.cpp`/`plugin.cpp`. Ripple constants were
  already exact; fixed `rad` (unnormalized, aspect-scaled), `ang` (y-up
  atan2, −π..π, forced 0 at center), EEL `x`/`y` (aspect-scaled fractions),
  the aspect fix around the UV transform, and the missing half-texel offset
  (was smearing every frame by half a pixel). The wave/composite paths are
  still unverified — covered by the wave-modes and video-echo items below.
- ~~Remaining wave modes (2–7 proper).~~ Done: full DrawWave port — all 8
  modes (mode 8 is unreachable in the original too: `wave_mode % 8`), the
  `fWaveScale/128` + `fWaveSmoothing` display-waveform preprocessing,
  volume-modulated alpha, `wave_brighten` color maximization, SmoothWave
  tessellation, mode-7 dual-strip break, thick/dots 4-pass draw. Also fixed
  the screen-Y convention across wave/custom-wave/shape drawing (MilkDrop's
  2D ortho has negative height: NDC y=−1 is the top).
- ~~Video echo + composite effects.~~ Done: `composite.rs` ports
  ShowToUser_NoShaders — echo (zoomed/flipped second layer mixed by
  `echo_alpha`), gamma as a saturating multiply (equivalent to the
  original's repeated additive draws), the `fShader` corner wash, and the
  `brighten`/`darken`/`solarize`/`invert` blend-mode filters in original
  order; `darken_center` diamond drawn with the borders.
- ~~Motion vectors.~~ Done: `motion.rs` ports DrawMotionVectors — the
  `mv_x`×`mv_y` trail grid (fractional counts shift spacing, `mv_dx/dy`
  offsets, `mv_l` length, 64×48 cap), each trail reverse-propagated through
  the warp mesh's UV grid, stamped onto the pre-warp frame so the warp
  drags the trails into the feedback. The nine `mv_*` vars are now
  per-frame writable.
- ~~Preset auto-switch + blending.~~ Done: full port of the original's blend
  machinery — soft cuts run both presets (dual per-frame equations, non-motion
  vars cosine-mixed with booleans snapping at 0.5, both warp UV meshes blended
  per-vertex through a random wipe/plasma/radial pattern from
  RandomizeBlendPattern/GenPlasma, both presets' custom waves/shapes at
  crossfading alpha, dual wave-mode geometry resample-blend, the
  echo-orientation fade-out/fade-in special case, `CBlendableFloat`-style
  linear default ramps). Auto-switch clock: 16s + rand(10s) + 2.7s auto blend;
  manual next/prev/random use the 1.7s user blend. Hard cuts on loudness
  spikes (adaptive threshold, doubles on cut, 60s-halflife decay) exist but
  ship disabled (`hard_cuts_disabled`), like the original. The engine clock
  is now global (not per-preset) and `progress` tracks the real
  load→next-switch window. New modules: `blend.rs`, `runtime.rs`
  (`PresetRuntime`), `border.rs` (split from `wave.rs`).
- ~~On-screen preset picker.~~ Done: the 8×8 font and the picker-overlay
  drawing moved from `avs` into shared `vis-api::font`/`vis_api::overlay`
  modules (statically linked — not part of the plugin ABI, no version bump),
  and MilkDrop wires the same Tab/↑/↓/Enter/Esc handling as AVS. Picker loads
  use the 1.7s user soft-cut blend; auto-switch cuts are deferred (stay queued
  in the engine) while the picker is open so the list doesn't shift mid-browse.
- ~~Host-side plugin picker.~~ Done: a "VIS PLUGIN" settings-panel row cycles
  the active plugin (close → switch → reopen when the vis window is live), the
  choice persists as `vis_plugin` in config.toml (restored by full
  `VisPlugin::name()` on launch), and the vis-window title is plugin-aware.
  The saved `vis_preset` is shared across plugins: a name from the other
  plugin's list simply falls back to the first preset on switch.
- ~~MilkDrop 2 (`.milk` with HLSL `warp_1=`/`comp_1=` shaders).~~ **Done**
  (2026-08-14): the plugin renders on wgpu (softbuffer/CPU stays the fallback
  backend and the test path; `WAC_MILK_NOGPU=1` forces it), and MD2 preset
  shaders run through a pure-Rust HLSL→WGSL translator (`hlsl/` — lexer,
  parser, type-inferring emitter) against the `gpu/md2_wgsl` ABI: the full
  `ApplyShaderParams` uniform set, six synthesized noise textures, and the
  blur1/2/3 pyramid. Any translate/compile failure logs and falls back to the
  MD1 fixed pass — never a crash or black window. A fourth bundled preset
  ("wac - shader glow") exercises the shader path. Verification tools:
  `cargo run -p milkdrop --example md2shot -- <preset> <png>` (headless
  offscreen render; `--blend <preset2>` shoots a mid-soft-cut frame) and
  `--example hlsl_corpus -- <dir>` (translator coverage over local presets).
  The former MD2 niceties are **all done** (2026-08-14):
  - ~~Custom preset textures.~~ Done: unknown `sampler_<name>`s become
    group-1 bindings (FW/FC/PW/PC prefixes incl. reversed spellings,
    `rand00..rand15` slots with prefix filters, `texsize_<name>`), loaded
    from `textures/` beside/inside the presets dir then the presets dir
    itself (jpg/png/tga/bmp, case-insensitive; missing → black + warning).
  - ~~Dual-pipeline shader blending.~~ Done: soft cuts run *both* presets'
    warp/comp shaders (old full, new alpha-blended by the per-vertex
    blend-pattern alphas), each with its own uniforms/textures.
  - ~~MD1 presets through MD2 default shaders.~~ Done: GenWarp/GenComp
    PShaderText ported — the GPU path always runs the shader pipeline,
    baking fixed-function params verbatim (incl. the %.2f decay-rounding
    quirk). CPU backend unchanged.
  - ~~HLSL arrays (`float x[4]`).~~ Done in the translator.
- ~~Beat detection.~~ Done with the blending work: the original has no
  separate beat detector for hard cuts — its trigger is the summed relative
  loudness (bass+mid+treb, already computed plugin-side from the spectrum)
  spiking past the adaptive threshold, which is exactly what shipped. No host
  `is_beat` needed.

## Visualizer polish (wac's built-in spectrum/scope)

- ~~Oscilloscope line interpolation.~~ Done: `VizMode::Scope` draws a vertical
  span from the previous sample's y to the current one per column — a
  continuous trace instead of one dot per sample.
- ~~Spectrum peak-hold dots.~~ Done: `viz_peaks: Vec<f32>` on `App` snaps up to
  each bar and decays ~0.03/tick (~1.7 s full-scale at the 50 ms redraw tick),
  drawn as a 1px cap per bar in viscolor index 23 (`--shot` shows synthetic
  caps).
- ~~Keyboard navigation for menus.~~ Done: while a menu is open, ↑/↓ move the
  selection (wrapping, skipping disabled rows), Enter invokes it, Esc
  dismisses — on the main Options menu, the EQ presets dropdown, and the
  playlist button flyouts (`menu.rs`: `move_sel`/`selected_action`; per-window
  keyboard interception ahead of the normal shortcut handling).
- ~~Vis-window random-preset hotkey.~~ Done: Space jumps to a random preset
  (the classic AVS binding; inert while the Tab picker is open), and y/u step
  prev/next like the original. `r` still works.
- ~~Picker highlight going stale.~~ Fixed: cycling presets (←/→, y/u, r)
  while the Tab picker is open now moves the picker highlight to the newly
  loaded preset. (A preset-name toast on switch was tried and removed by
  request — original AVS showed no on-screen text on preset switches.)
- ~~Song-title fade-in.~~ Done: the main-display marquee (normal + shade)
  fades the title in over ~0.8 s whenever the shown title changes (track
  change, or tags completing on the current track), restarting the marquee
  scroll; ticks keep repainting through the fade even when paused.

## Future features (Winamp parity)

- **Configurable keyboard shortcuts + global hotkeys** (currently fixed).
- **File associations** — register WAC for audio files / `.m3u` (per-OS).
- **App icon** for the binary/window (macOS shows the generic terminal icon).
- **Autostart option** — Windows `Run` key, Linux XDG autostart, macOS LaunchAgent.
- **Marquee/title scroll toggle + speed.**
- **Allow deleting playlist files from disk** (a small playlist pref).
