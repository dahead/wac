# Open tasks

Backlog of things that are **not yet specified** — each entry is a sketch plus
the questions that have to be answered before it can be built. Nothing here is
decided.

Earlier open items — snap/dock follow-ups, `install.sh` parity, Windows/macOS
install scripts, macOS packaging — are not repeated here; they live in the old
root-level `TASKS.md`: `git show ec4cc20^:TASKS.md`.

## Tray icon (Linux / macOS / Windows)

A system-tray/status-bar icon with a small menu. First cut: **Exit**, **Version**,
**About**, **Settings**, …

To work out:
- Menu contents beyond the four above — play/pause/next/prev? current track as a
  disabled header? show/hide the main window on left-click?
- Crate choice (`tray-icon` is the sibling of the `global-hotkey` crate already
  used in `app/src/hotkeys.rs`, so it shares the event-loop integration story).
- Linux reality check: the tray is StatusNotifierItem over D-Bus, not X11/Wayland.
  Waybar/Hyprland need a tray module enabled; there is no fallback if it isn't.
  Decide what happens when no host is present — silently skip, or log.
- Relationship to MPRIS (`app/src/mpris.rs`), which already exposes
  play/pause/next/prev to waybar and `playerctl`. Overlap to avoid.
- Does closing the last window minimize to tray or quit? Today closing quits.
- Icon asset: none exists yet (also missing as an app icon — see the app-icon
  item in the old backlog).

## Copy title/artist + current time, YouTube-style

YouTube's "copy link at current time" equivalent: put the playing track and the
playback position on the clipboard.

To work out:
- Exact payload. `Artist – Title` alone, or with a timestamp
  (`Artist – Title @ 03:21`)? A file path/URI variant for pasting into another
  player? Possibly two separate actions.
- Trigger: keyboard shortcut, main-window Options menu entry, playlist context
  menu, tray menu — or several.
- Timestamp format (`3:21` vs `03:21`, hours when > 1 h) and whether it should
  reuse `app/src/tracks.rs::format_title` / the title-format presets.
- Clipboard on Wayland needs a live surface and a data-source that outlives the
  copy; `arboard` handles this but the details matter. Check what happens when
  wac is the only window and it is shaded.
- What "current time" means while paused, stopped, or in remaining-time display
  mode.

## Rebuild the menu and settings dialog from scratch

The Options menu (`app/src/menu.rs`) and the non-skinned settings panel
(`app/src/settings_window.rs`, plain dark toggle/cycle rows) both grew ad hoc.
Replace them with a deliberately designed pair.

To work out:
- Scope: is this a visual redesign, a restructure of *which* settings exist and
  how they are grouped, or both?
- Skinned or not? The settings panel is deliberately un-skinned today; Winamp's
  own preferences window is a native dialog, so there is precedent either way.
- Whether the menu should stay a hand-rolled sprite menu or become a real
  widget layer — that decision drives the tray menu and any future dialogs too.
- Categories/tabs (Playback, Output, Skins, Visualization, Plugins, Hotkeys, …)
  and where the DSP prefs window (`app/src/prefs_window.rs`) fits.
- `settings_window.rs` and `menu.rs` are already near the size limit; plan the
  module split before writing.

## macOS: `Ctrl+D` double size does nothing

Reported from the Windows/macOS pass (old backlog, 2026-08-14): the shortcut is
not picked up on macOS, while toggling double size from the settings panel still
works. Works on Linux/X11 and Windows.

Re-read it in light of the Hyprland finding (2026-08-20): the same *symptom* is
produced by a refused resize, not by a lost key. `View::forced_resize` now
returns whether the size was actually granted and `toggle_double_size` rolls the
toggle back with a `tracing::warn!` when it wasn't — so the two causes are now
distinguishable on the machine.

To work out:
- Run wac on macOS with logging on and press `Ctrl+D`. A warning line means the
  window refused the size; silence means the key never arrived.
- If the key never arrives: check whether macOS swallows `Ctrl+D`, and whether
  `app/src/app_main.rs:348` (`"d" | "D"` + `modifiers.control_key()`) sees the
  event at all — winit reports `logical_key` text differently per platform.
- If the resize is refused: `View::forced_resize` pins min==max before
  requesting; on macOS `NSWindow` min/max constraints may fight a live window.
- Either way, does the settings-panel toggle really work, or does it only flip
  the flag while the window keeps its size (the same desync just fixed for
  Wayland)? Verify visually, not from the config file.
