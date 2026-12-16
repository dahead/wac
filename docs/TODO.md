# Open tasks

Backlog of things that are **not yet specified** — each entry is a sketch plus
the questions that have to be answered before it can be built. Nothing here is
decided.

Earlier open items — snap/dock follow-ups, `install.sh` parity, Windows/macOS
install scripts, macOS packaging — are not repeated here; they live in the old
root-level `TASKS.md`: `git show ec4cc20^:TASKS.md`.

## Tray icon: what is still missing

The tray icon exists on Linux (StatusNotifierItem via `ksni`) and Windows
(`tray-icon`), with Winamp's main menu (open, windows, visualization, options,
playback, exit) and a tooltip naming the current track; it is built in
`app/src/tray.rs` from a state snapshot the app pushes every `about_to_wait`.
Still open:

- Left click: today it opens the menu (`MENU_ON_ACTIVATE`). Winamp restores and
  raises the windows instead. Wayland may refuse the raise (focus stealing,
  xdg-activation); is "re-open the windows" good enough there?
- Middle click (`secondary_activate`) as play/pause and the mouse wheel over the
  icon (`scroll`) as volume, as far as the tray hosts deliver those events. The
  Windows backend reports clicks but possibly no wheel.
- Minimize to tray: does closing or minimizing the main window hide wac into the
  tray instead of quitting? An option in the settings panel? winit cannot hide a
  window on Wayland, so there the windows would have to be closed and
  re-created.
- A "Main Window" entry only makes sense once the main window can be hidden.
- Keyboard shortcuts shown next to the entries (ksni `shortcut`, `tray-icon`
  accelerators).
- The icon showing the playback state (pause bars, stop square), drawn in code
  like the current one.
- Winamp's optional tray controls: separate icons for previous, play, pause,
  stop and next.
- macOS: no tray at all yet (`Tray::new` returns `None`).
- Icon asset: the tray icon is drawn in code; a real app icon is still missing.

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
produced by a refused resize, not by a lost key. Since 2026-09-07 a refused
resize is no longer a dead end — `crate::app_windows::resize_view` re-creates the
window at the requested size and logs `compositor refused the window size;
re-created the window instead`. On macOS that means the shortcut either works
now, or the key never arrives at all.

To work out:
- Run wac on macOS with logging on and press `Ctrl+D`. The window resizing (with
  or without that info line) means it works; nothing at all in the log and no
  resize means the key never arrived.
- If the key never arrives: check whether macOS swallows `Ctrl+D`, and whether
  the `"d" | "D"` + `modifiers.control_key()` arm in `app/src/app_main.rs` sees
  the event at all — winit reports `logical_key` text differently per platform.
- Does the settings-panel toggle behave the same way? Verify visually, not from
  the config file.
- If the window is re-created on macOS where it need not be, check why
  `View::forced_resize` reports a refusal there: it pins min==max before
  requesting, and `NSWindow` min/max constraints may fight a live window.

## Jump-to bookmarks (in-track marks)

Save the playing track together with its playback position, so a good passage or
a chapter inside a long track can be jumped to directly later. A mark is
`(path, seconds)`; a track can carry several.

To work out:
- Winamp's own "Bookmarks" (`Ctrl+Alt+B`) store whole *tracks*, no position.
  Decide whether wac ships in-track marks only, Winamp-parity track bookmarks
  too, or both in one list.
- Storage: a separate `~/.config/wac/bookmarks.toml`, or a section in the
  existing `config.toml` (`app/src/config.rs`). `.m3u` cannot express an offset,
  so exporting marks is a new file format either way.
- Track identity: absolute path? What happens when the file is moved or renamed
  — drop the mark silently, keep it dangling, or match by metadata tags?
- Labelling a mark ("chorus", "solo") needs a text-input widget, which the app
  does not have — `TEXT.BMP` is a single-case bitmap font and no editing control
  exists. Either build one, or keep marks unlabeled and identified by timestamp.
- UI surface: own window (skinned like the playlist, or unskinned like the
  settings panel), a playlist MISC flyout entry, the main Options menu, or only
  keyboard shortcuts — set-mark, next-mark, previous-mark.
- Should marks be drawn as ticks on the main-window seek bar? That means drawing
  over the skin's posbar sprite; check it stays readable across skins.
- Jump semantics: seek exactly to the stored second, or a lead-in of 1–2 s
  before it? What happens when the bookmarked track is not the current one —
  enqueue and play, or replace the queue?
- Overlap with the "copy title/artist + current time" item above: both need one
  definition of "current position" while paused, stopped, or crossfading.
- Write timing: persist on every set/delete, or once at exit like the rest of
  the saved state?

## Audio output: the rest of the review

A read-through of the output path (`audio/src/{output,resample,decode,thread,
eq,shared}.rs`). Fourteen pieces of it are built: dropout counting, the 5.1
downmix and reopening a stream the device dropped in `860dc0f`; the clip guard;
the three cost items — the resampler kernel, the buffer plumbing and the
controller's poll interval; integer rounding with TPDF dither, the mono mapping
and the Opus decoder; and, for a device addressed directly, selecting it by PCM
rather than by description, writing it at its own bit depth, and opening it at
the source rate. What the measurements said is recorded in `bench_*`
(`cargo test --release -p audio -- --ignored --nocapture bench`) and, for the
output stage, in `dither_response`, `output_devices` and `source_rates`.

Two are left below, and two more were closed without being built — those are
under "Decided against" at the end, with the measurements behind each, so they
are not proposed again from scratch.

(Counts in this section have been wrong twice, both times by assuming the list
only shrinks. "Twelve items, seven done, five below" listed seven; "five below"
after the dither item still listed six, because finishing it uncovered the I32
one. Two: streaming and CUE sheets.)

### Formats

**Local files only.** `decode::open_format` is `File::open`, so there is no
http/https and therefore no internet radio — arguably Winamp's second feature
after skins.

To work out:
- A `MediaSource` impl over a buffered network reader is the mechanical part.
  The harder parts: what the seek bar and duration mean for a live stream, how
  ICY metadata reaches the title display, and what reconnect looks like.
- Does the playlist model hold a URL at all? `tracks.rs` is path-shaped today,
  and `m3u.rs` would need to stop resolving entries against the filesystem.
- Buffering policy is a different problem from the local one — `buffer_frames`
  is sized for decode latency, not network jitter.

**No CUE sheets.** A single-file album rip cannot be split into tracks.

To work out:
- Parse alongside the audio file (`album.flac` + `album.cue`), or only when the
  `.cue` is opened directly?
- This is the same "a playlist entry is a path" assumption the streaming item
  hits, plus an in-file offset — and the jump-to-bookmarks item above needs the
  same thing. Worth settling the three together.

### Decided against

Not built, and not open either. Both were closed on a measurement rather than a
preference; the numbers are here so the question does not get reopened from a
blank page.

**Realtime thread priority — no.** cpal does not request it and the decoder
thread is an ordinary thread, so a compositor repaint can preempt either, and
the `audio_thread_priority` crate would have handled both platforms. The
instrument that was built to justify it argued the other way.

*The instrument.* Every output callback records the wall-clock gap since the
previous one against the audio that one delivered (`note_callback` in
`audio/src/output.rs`, counters beside the underrun ones in `Shared`). Over the
period, jitter; over twice the period, the device has nothing left to play.
Twice is not a guess: cpal's ALSA backend starts playback at two periods filled,
and the lead the same callback reads from the stream timestamps
(`playback - callback`, from `snd_pcm_status_get_delay()`) confirms it at 23.7 ms
against an 11.61 ms period.

*Validated, because a zero reading is otherwise worth nothing.* The same
1.2-second `SIGSTOP` that `pw-top`'s ERR column slept through registers here as
one late callback with a 1202 ms gap —
`cargo test --release -p audio -- --ignored --nocapture stall`. The lead half
does **not** see that stall: it stayed at 23.7 ms right through it, because ALSA
takes the xrun and re-prepares the stream before the next callback is entered.
The lead calibrates the threshold; only the gap detects the fault.

*What it measured* (16 cores, PipeWire via cpal's ALSA backend, 48 kHz, 11.61 ms
period; `cargo test --release -p audio -- --ignored --nocapture under_load`,
25 s ≈ 2150 callbacks per run):

- Idle, 4 runs: **zero** late callbacks. Worst gap 21.4 ms — 1.84 periods, so
  the normal jitter on this stack comes within 6% of the threshold without ever
  crossing it.
- 32 spinning threads on 16 cores, 15 runs: 0 late in 8 of them, 1–5 in 6, and
  14 in one outlier. Worst gap 38.8 ms (3.3 periods). Ring underruns: 0 in every
  run, loaded or not.
- The callback's own work is 0.01–0.10 ms typical, 2.4 ms at worst, against the
  11.61 ms period. `fill` is never what makes the gap — the thread simply is not
  scheduled.

*The decision*, 2026-09-11: a handful of misses per 25 seconds, only under
double core oversubscription and never at idle, with no underrun behind any of
them, does not earn the RTKit plumbing and the "what if the request is refused"
question that comes with it. What would reopen it: the same instrument reading
worse on Windows or macOS, which are unmeasured, or on a machine with fewer
cores than this one.

**Codecs beyond Opus — no.** WavPack, Musepack, APE, WMA, TTA and DSD are
absent, and the entry said to count the extensions in the music directories
before deciding. Counted, 2026-09-11, over 509 files in `~/Music`: 454 mp3, 8
webm, 3 mp4, 1 m4a, and nothing else audio. Not one file in any of the six
formats. Each would have been a second decoder to keep working, and the ones
symphonia cannot demux either (WavPack, APE, DSD) would have needed
`audio/src/decode.rs` to stop assuming a single symphonia `FormatReader`.

That count did turn up something smaller: `AUDIO_EXTS` in `app/src/tracks.rs`
takes `mka` but not `webm`, and `m4a`/`m4b` but not `mp4`, though symphonia's
`all` feature reads each pair with one demuxer. The 11 video-container files in
that library are filtered out by extension, not by any decoder limit. Whether
they belong in a playlist at all is undecided.

## Remember window positions on Wayland

Save where each window is when wac quits and put it back there at the next
start. On Windows, macOS and X11 this already happens: the positions are stored
as `main_pos`, `eq_pos`, `pl_pos`, `prefs_pos` and `settings_pos` in the config
and applied by `App::restore_positions` (`app/src/app_windows.rs`). On Wayland
both halves are skipped (`positioning_supported()` in `app/src/view.rs`), since
a client can neither read nor set its own position there, so on Hyprland every
start puts the windows wherever the compositor chooses.

To work out:
- Approach. Compositor IPC: on Hyprland, read the positions from
  `hyprctl clients -j` and set them with
  `hyprctl dispatch movewindowpixel exact X Y,address:…` (or the same over its
  socket). That means one backend per compositor (Hyprland, Sway, KDE, …).
  Alternatively a Wayland session-restore protocol, if the compositors wac runs
  on implement one by now. Or only document window rules for users to set.
- Tiled vs. floating: Hyprland tiles new windows, and a position means nothing
  for a tiled window. Does wac make its windows float itself, or is that left
  to a window rule?
- Telling wac's windows apart over IPC: by title (`wac`, `wac — settings`, …),
  by PID, or both, and what happens with a second instance when single-instance
  mode is off.
- The docked main/EQ/playlist stack must come back still docked, including in
  double size and shade mode.
- The vis window's position is not saved on any platform today. Include it?
- A saved position on a monitor that is no longer connected: `restore_position`
  applies it unchecked on every platform. Clamp it to a connected output.
- When to save: only on exit, or also after a move, as the throttled autosave
  already does on the other platforms.
