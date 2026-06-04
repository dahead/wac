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

Things classic Winamp 2.x exposed in Preferences that WAC currently hardcodes or omits.
(In-scope = fits WAC's Linux/macOS/Win, no-plugin-ABI design.)

### Planned (this batch — one commit each, in order)

1. **Output buffer length.** WAC hardcodes the output buffer-ahead at 0.5 s (`audio/src/thread.rs`
   `target = out_rate*ch/2`). Make it configurable (ms). Also shortens the ~0.5 s pre-roll before a
   crossfade/skip is audible — trade latency vs underrun safety.
2. **Output device selection.** WAC always uses `default_output_device()` (`audio/src/output.rs`);
   let the user pick from `cpal` device enumeration. Live change recreates the engine (rate/channels
   are baked into `Shared`).
3. **Title display format.** WAC hardcodes `"{artist} - {title}"` (`app/src/tracks.rs`). Offer a
   cycle of preset templates (Artist - Title / Title / …[Album] / Filename).
4. **ReplayGain mode + preamp.** WAC has on/off only (`audio/src/shared.rs`). Add OFF/TRACK/ALBUM
   mode + an RG preamp; read `REPLAYGAIN_ALBUM_GAIN` too.
5. **Window snapping/docking toggle** (Win/macOS/X11). WAC always docks where the platform allows;
   add an opt-out. (Wayland is already a no-op.)
6. **EQ: default preset + working AUTO per-track load.** The AUTO per-track lookup is a stub
   (`app_playlist::auto_apply_eq_preset`). Resolve a per-track preset from
   `~/.config/wac/eq_presets/<file-stem>.eqf` (with "Save preset for this file" / "Set as default"
   in the EQ menu), falling back to a configurable default preset.
7. **"Enqueue vs play" default when adding files.** Toggle whether opening files replaces+plays or
   appends to the queue.

### Deferred (not this batch)

- **Configurable keyboard shortcuts + global hotkeys.** WAC's are fixed (`app/src/hotkeys.rs` + the
  hardcoded keymap in `app_main::handle_key`); Winamp let you rebind them.
- **Single-instance mode.** Opening a file should be able to enqueue into the running instance
  instead of launching a new process (Winamp's "allow only one instance").
- **File associations.** Register WAC as the default handler for audio files / `.m3u` (per-OS).
- **Marquee/title scroll toggle + speed.** WAC always scrolls at a fixed rate.
- **Separate manual-skip crossfade length.** "XFADE ON SKIP" is a toggle reusing `crossfade_secs`;
  Winamp had an independent length for manual vs automatic changes.
- **Allow deleting playlist files from disk** — a small playlist-behavior pref Winamp exposed.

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
