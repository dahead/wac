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
eq,shared}.rs`). Eleven pieces of it are built: dropout counting, the 5.1
downmix and reopening a stream the device dropped in `860dc0f`; the clip guard;
the three cost items — the resampler kernel, the buffer plumbing and the
controller's poll interval; and integer rounding with TPDF dither, the mono
mapping and the Opus decoder. What the measurements said is recorded in `bench_*`
(`cargo test --release -p audio -- --ignored --nocapture bench`) and, for the
quantizer, in `dither_response`.

The six below are what is left — one of them the unbuilt half of an item that is
otherwise done, and one of them found while finishing another. Grouped by what
they affect, not by priority.

(Counts in this section have been wrong twice. "Twelve items, seven done, five
below" listed seven; "five below" after the dither item was finished still
listed six, because finishing it uncovered the I32 one and the list did not
shrink.)

### Quality

**Integer formats past 16 bits never open.** `start_stream` handles F32, I16 and
U16 and returns `AudioError::UnsupportedFormat` for anything else — so choosing
an ALSA hardware device by name fails outright on this machine, where every HDA
output (the analog jack, all three HDMIs) negotiates I32 and only the USB DAC
comes up I16. Found while checking whether the integer path was reachable at
all, by enumerating `default_output_config()` across `cpal::default_host()`.

To work out:
- I32 and I24 are one `OutSample` impl each, and `LSB` already tells the dither
  what one step is worth — at 24 bits that is -139 dBFS, so the honest answer
  is probably to open the format and leave dither to the 16-bit path alone.
- cpal's I24 is a packed three-byte type; check what the ALSA backend hands the
  callback before assuming the `SizedSample` impl lines up with it.
- Is the whole thing moot? Opening a hardware device directly takes the card
  away from PipeWire — the same "bit-perfect output" question the device-rate
  item below turns on. Both want one answer.

**The device rate is inherited, never chosen.** `audio/src/output.rs:118` takes
`default_output_config()`, so every 44.1 kHz file is resampled to whatever the
device defaults to. `supported_output_configs()` would allow opening at the
source rate, and the resampler already has an exact passthrough for that case.

To work out:
- Changing rate per track means reopening the stream *and* re-sizing `Shared`,
  which the decoder thread captured `out_rate`/`out_ch` from. That is an engine
  rebuild, not an output-stage change. Is it worth it?
- What happens mid-playlist when consecutive tracks differ in rate — reopen
  between tracks (a gap, and gapless/crossfade both break), or only on an
  explicit stop?
- Shared devices: taking the device at 44.1 kHz makes PipeWire resample it back
  anyway unless the graph follows. Measure before assuming a gain exists.
- Does this belong behind a preference ("bit-perfect / exclusive output")?

### Stability and cost

**No realtime thread priority.** cpal does not request it and the decoder
thread is an ordinary thread, so a compositor repaint can preempt either. The
`audio_thread_priority` crate handles both platforms.

The measurement is no longer missing. The output callback now times itself —
`note_callback` in `audio/src/output.rs`, counters next to the underrun ones in
`Shared` — and the decision below is a judgement call, not a blocked one.

*The instrument.* Every callback records the wall-clock gap since the previous
one against the audio that one delivered. Over the period, jitter; over twice
the period, the device has nothing left to play. Twice is not a guess: cpal's
ALSA backend starts playback at two periods filled, and the lead the same
callback reads from the stream timestamps (`playback - callback`, which cpal
derives from `snd_pcm_status_get_delay()`) confirms it at 23.7 ms against an
11.61 ms period.

*Validated, because a zero reading is otherwise worth nothing.* The same
1.2-second `SIGSTOP` that `pw-top`'s ERR column slept through registers here as
one late callback with a 1202 ms gap —
`cargo test --release -p audio -- --ignored --nocapture stall`. The lead half
does **not** see that stall: it stayed at a healthy 23.7 ms right through it,
because ALSA takes the xrun and re-prepares the stream before the next callback
is entered. The lead calibrates the threshold; only the gap detects the fault.

*What it measures* (16 cores, PipeWire via cpal's ALSA backend, 48 kHz, 11.61 ms
period; `cargo test --release -p audio -- --ignored --nocapture under_load`,
25 s ≈ 2150 callbacks per run):

- Idle, 4 runs: **zero** late callbacks. Worst gap 21.4 ms — 1.84 periods, so
  the normal jitter on this stack comes within 6% of the threshold without ever
  crossing it.
- 32 spinning threads on 16 cores, 15 runs: 0 late in 8 of them, 1–5 in 6, and
  14 in one outlier. Worst gap seen 38.8 ms (3.3 periods). Ring underruns: 0 in
  every run, loaded or not.
- The callback's own work is 0.01–0.10 ms typical, 2.4 ms at worst, against the
  11.61 ms period. So `fill` is never what makes the gap — the thread simply is
  not scheduled. If priority goes anywhere it is the cpal callback thread; the
  decoder thread still shows nothing.

*The limit of this reading.* Neither counter can say whether a late callback was
audible. The ring-underrun counter measures the decoder keeping up, not the
device, and the lead resets across ALSA's own recovery. What is established is
frequency and magnitude, not cost.

To decide:
- Is a handful of misses per 25 seconds, only under 2x core oversubscription and
  never at idle, worth the RTKit plumbing? On these numbers the honest answer
  looks like no — but that is a call to make, not one to assume.
- Linux needs RTKit or `CAP_SYS_NICE`; what is the behaviour when the request
  is refused, and should that be visible or silent?
- Windows/WASAPI and macOS are unmeasured; the instrument is portable, the
  numbers above are not.

### Formats

**Codecs beyond Opus.** Opus is in (`audio/src/opus.rs`, libopus registered as
a symphonia codec). Still absent: WavPack, Musepack, APE, WMA, TTA, DSD.

To work out:
- Which of these actually matter for this collection? Count the extensions in
  the music directories before deciding — the answer may well be none of them,
  and each one is a second decoder to keep working.
- Opus needed no new abstraction because symphonia's OGG demuxer already read
  the stream. A codec symphonia cannot demux either (WavPack, APE, DSD) is a
  different job: `audio/src/decode.rs` assumes one symphonia `FormatReader`.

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
