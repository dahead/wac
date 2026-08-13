# Open tasks

Consolidated backlog (replaces the old `TODO.md`, `TODO_NEXT.md`, and the
`ROADMAP.md` loose-ends). The app is feature-complete and ships; everything here
is polish, fidelity, or platform follow-up.

## Known issues

- **macOS: `Ctrl+D` double-size hotkey does nothing.** Works on Linux/Windows;
  the shortcut isn't picked up on macOS (toggling from the settings panel still
  works).
- **Some imported AVS presets render imperfectly.** The engine implements a
  subset of AVS's effects; a few components are still skipped (AVI, SVP),
  Text renders through the built-in 8×8 bitmap font rather than the preset's
  Windows font, and Picture resolves image files against the preset's own
  directory. The bundled presets
  (`avs/presets/`) are built only from fully-supported components. (All 24
  built-in Movement modes — incl. slight fuzzify, blocky partial out,
  quadrant, 6-way kaleida — are now ported bit-exactly.)

## Platform follow-up

- **Windows: broad manual testing.** Builds and runs; needs a full feature pass
  (WASAPI audio, DX12/Vulkan render, `%APPDATA%\wac` paths, `.dll` plugin load,
  menus, single-instance via named pipe).
- **Windows install/uninstall scripts.** `scripts/install.ps1` /
  `uninstall.ps1` (Start-menu shortcut + deploy `avs.dll`/presets), to match the
  Linux `install.sh`/`uninstall.sh`. The release zip is portable (run in place),
  so this is convenience only.
- **macOS packaging parity.** `scripts/package.sh` is now OS-aware (`-macos`
  tarball, `.dylib` plugins); give macOS a proper app bundle / icon and verify
  the build end-to-end.

## AVS visualizer

- **Main-window preset menu.** Selection today is in the AVS window (←/→ cycle,
  `r` random, Tab picker). A main-window Options entry could open the picker; a
  flat dropdown won't fit 40+ presets in the 116px window (needs the picker or a
  scrollable menu).
- **Recursive preset scan.** The vis-plugin scans only the top level of the
  presets dir; recurse into subfolders for users who organize presets.
- **Engine fidelity.** Remaining unimplemented components: AVI, SVP. (Done
  so far: Dynamic Distance Modifier, Custom BPM, Text, Picture; bit-exact
  blend/blur/blitter rounding incl. Blur's round-up mode; the global render
  mode honored by all BLEND_LINE-family draw effects; Movement rebuilt as the
  original's static per-pixel `trans_tab` — all 24 built-in modes, custom EEL
  run per pixel, subpixel BLEND4, source-mapped translate.)

## Visualizer polish (wac's built-in spectrum/scope)

- **Oscilloscope line interpolation.** `visualizer_sprites` (`VizMode::Scope` in
  `app/src/main_window.rs`) plots one dot per sample; draw a connected vertical
  span between consecutive samples for a continuous trace.
- **Spectrum peak-hold dots.** Per-bar peak that rises and decays each frame
  (`viz_peaks: Vec<f32>` on `App`, updated in the viz loop, drawn as a 1px cap
  per bar using viscolor index 23).
- **Keyboard navigation for menus.** Menus open by GUI-button click; add
  ↑/↓/Enter/Esc to drive an open menu (`menu.rs`: `move_sel` + `selected_action`;
  per-window key interception for the Options/EQ-preset/playlist-flyout menus).

## Future features (Winamp parity)

- **Configurable keyboard shortcuts + global hotkeys** (currently fixed).
- **File associations** — register WAC for audio files / `.m3u` (per-OS).
- **App icon** for the binary/window (macOS shows the generic terminal icon).
- **Autostart option** — Windows `Run` key, Linux XDG autostart, macOS LaunchAgent.
- **Marquee/title scroll toggle + speed.**
- **Allow deleting playlist files from disk** (a small playlist pref).
