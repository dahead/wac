# TODO

Known bugs and follow-up work, deferred for the future.

## Bugs

- **macOS: `Ctrl+D` double-size hotkey does nothing.** The double-size toggle works on Linux but
  the `Ctrl+D` shortcut is not picked up on macOS. (Toggling double size from the settings panel
  still works.)

## Platform testing

- **Windows: the whole app is untested.** It builds (see `scripts/build.ps1`), but no feature has
  been exercised on Windows yet. Needs a full pass: audio (WASAPI), rendering (DX12/Vulkan), config
  path (`%APPDATA%\wac`), `.dll` plugin loading, the UI/menus, and **single-instance mode** (uses a
  Windows named pipe rather than the Unix socket; only verified on Linux/Hyprland so far).

## Future features

- **App icon for the binary.** Ship a proper application/window icon (on macOS the binary currently
  shows the generic terminal icon).
- **Autostart as an option.** Optional launch-on-login: Windows registry `Run` key, Linux systemd
  user unit / XDG autostart, macOS LaunchAgent.

## Customization parity with Winamp (audit 2026-06-04)

Things classic Winamp 2.x exposed in Preferences that WAC currently hardcodes or omits.
(In-scope = fits WAC's Linux/macOS/Win, no-plugin-ABI design.)

### Backlog

- **Configurable keyboard shortcuts + global hotkeys.** WAC's are fixed (`app/src/hotkeys.rs` + the
  hardcoded keymap in `app_main::handle_key`); Winamp let you rebind them.
- **File associations.** Register WAC as the default handler for audio files / `.m3u` (per-OS).
- **Marquee/title scroll toggle + speed.** WAC always scrolls at a fixed rate.
- **Allow deleting playlist files from disk** — a small playlist-behavior pref Winamp exposed.

Already covered elsewhere: **autostart** (above), **minimize-to-tray** (DIFF-FEATURES; `tray-icon`
pulls GTK on Linux), **app icon** (above), **custom skin cursors** (de-scoped).

