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
