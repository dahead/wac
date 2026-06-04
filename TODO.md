# TODO

Known bugs and follow-up work, deferred for the future.

## Bugs

- **macOS: `Ctrl+D` double-size hotkey does nothing.** The double-size toggle works on Linux but
  the `Ctrl+D` shortcut is not picked up on macOS. (Toggling double size from the settings panel
  still works.)

## Platform testing

- **Windows: the whole app is untested.** It builds (see `scripts/build.ps1`), but no feature has
  been exercised on Windows yet. Needs a full pass: audio (WASAPI), rendering (DX12/Vulkan), config
  path (`%APPDATA%\wac`), `.dll` plugin loading, and the UI/menus.
- **macOS: ran well.** General usage is good; recursive directory adding to the playlist was
  implemented and works on macOS.

## Future features

- ~~**Remember window positions / visibility.**~~ **Done** (2026-06-04): which windows are open is
  persisted and restored (first run = Winamp layout, no DSP); per-OS outer positions are saved/restored
  on Windows/macOS/X11. Wayland still can't restore absolute coordinates (forbidden) — visibility is
  portable, coordinates are not. Saved both on clean quit **and** continuously as windows
  open/close/move/resize (`App::autosave_layout`, flushed each `about_to_wait`: visibility immediately,
  geometry throttled), so a force-kill/crash keeps the latest layout.
- **App icon for the binary.** Ship a proper application/window icon (on macOS the binary currently
  shows the generic terminal icon).
- **Autostart as an option.** Optional launch-on-login: Windows registry `Run` key, Linux systemd
  user unit / XDG autostart, macOS LaunchAgent.

## Customization parity with Winamp (audit 2026-06-04)

Things classic Winamp 2.x exposed in Preferences that WAC currently hardcodes or omits. Ordered
roughly by value/effort. (In-scope = fits WAC's Linux/macOS/Win, no-plugin-ABI design.)

- **Output buffer length.** WAC hardcodes the output buffer-ahead at 0.5 s (`audio/src/thread.rs`
  `target = out_rate*ch/2`). Winamp's output plugin made this configurable. Directly affects the
  ~0.5 s pre-roll before a crossfade/skip is audible — exposing it lets users trade latency vs
  underrun safety. **High value, low effort.**
- **Output device selection.** WAC always uses `default_output_device()` (`audio/src/output.rs`);
  Winamp let you pick the device. cpal can enumerate devices. Needs a stream rebuild on change.
- **Title display format.** WAC hardcodes `"{artist} - {title}"` (`app/src/tracks.rs`). Winamp had
  advanced title formatting (`%artist% - %title%`, track no., album, …). Add a format-string template.
- **ReplayGain mode + preamp.** WAC has on/off only (`audio/src/shared.rs`). Winamp exposed
  track-vs-album gain, an RG preamp, a non-RG preamp, and "prevent clipping". WAC reads only
  `REPLAYGAIN_TRACK_GAIN`.
- **Separate manual-skip crossfade length.** "XFADE ON SKIP" is now a toggle reusing `crossfade_secs`;
  Winamp had an independent length for manual vs automatic changes.
- **Configurable keyboard shortcuts + global hotkeys.** WAC's are fixed (`app/src/hotkeys.rs` + the
  hardcoded keymap in `app_main::handle_key`); Winamp let you rebind them.
- **Single-instance mode.** Opening a file should be able to enqueue into the running instance
  instead of launching a new process (Winamp's "allow only one instance" + "enqueue by default").
- **File associations.** Register WAC as the default handler for audio files / `.m3u` (per-OS).
- **Marquee/title scroll toggle + speed.** WAC always scrolls at a fixed rate; Winamp let you turn
  scrolling off and set the speed.
- **Window snapping/docking toggle.** Winamp had "snap to screen edges" / "snap windows together"
  switches; WAC always docks where the platform allows (no opt-out).
- **EQ: default preset + working AUTO per-track load.** The AUTO button exists but the per-track
  preset lookup is still a stub (see DIFF-FEATURES); Winamp also had a configurable default preset.
- **"Enqueue vs play" default when adding files**, and **allow deleting playlist files from disk** —
  small playlist-behavior prefs Winamp exposed.

Already covered elsewhere: **autostart** (above), **minimize-to-tray** (DIFF-FEATURES; `tray-icon`
pulls GTK on Linux), **app icon** (above), **custom skin cursors** (de-scoped).

## Code organization

- ~~**Split source files over 500 LOC into smaller per-concern modules.**~~ **Done** (2026-06-04):
  the three high/medium-priority offenders were carved into per-concern modules (purely structural,
  no behavior change; `cargo build` + `cargo test` green):
  - `app/src/main.rs` (~3994 → 909) → `view.rs`, `playlist_model.rs`, `cli.rs`, `shots.rs`,
    `tracks.rs`, `app_main.rs`, `app_eq.rs`, `app_playlist.rs`, `app_prefs.rs`, `app_settings.rs`,
    `app_windows.rs` (`impl App` methods bumped to `pub(crate)` where called cross-module).
  - `render/src/lib.rs` (~1334 → 727) → `gpu.rs`, `capture.rs`, `batch.rs`, `shader.wgsl`
    (WGSL via `include_str!`).
  - `audio/src/lib.rs` (~778 → 43) → `engine.rs`, `stream.rs`, `thread.rs`, `shared.rs`.

  Left as-is by design: `app/src/main_window.rs` (882) and `app/src/playlist_window.rs` (536) were
  the lowest-priority items and stay single-file at an acceptable size; generated
  `skin/src/sprites.rs` (~1585) was excluded (it's regenerated by `skin/tools/gen_sprites.py`).
