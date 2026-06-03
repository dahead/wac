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

- **Remember window positions / visibility.** The app does not remember the position or visible
  state of each window (main, playlist, EQ, DSP plugins). Save them to config and restore on launch,
  repositioning the windows (user comfort). _Caveat: Wayland forbids absolute window positioning
  (see `CLAUDE.md`), so exact on-screen coordinates can't be restored on Linux/Wayland — visibility
  state and relative placement are portable, absolute coordinates are not._
- **App icon for the binary.** Ship a proper application/window icon (on macOS the binary currently
  shows the generic terminal icon).
- **Autostart as an option.** Optional launch-on-login: Windows registry `Run` key, Linux systemd
  user unit / XDG autostart, macOS LaunchAgent.
