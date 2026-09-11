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
eq,shared}.rs`) turned up twelve items. Three were picked and are done in
`860dc0f` — dropout counting, the 5.1 downmix, and reopening a stream the
device dropped. The nine below are the remainder, unpicked and undecided.
Grouped by what they affect, not by priority.

### Quality

**Nothing clamps before the device.** `audio/src/output.rs:352` converts
`staging * vol * mg * bal` with no bound. Upstream gain is generous: EQ preamp
±12 dB plus per-band ±12 dB, ReplayGain preamp up to 4.0×, plus the DSP chain.
`dsp::Limiter` exists but is off by default. `dasp`'s f32→i16 cast saturates
(so it clips rather than wraps), and the f32 path hands the overshoot to the
server, which clips it. Either way it is hard clipping.

To work out:
- Soft clip, a real limiter, or a plain clamp? A clamp is honest and cheap; a
  limiter changes the sound of loud material even when it would not have
  clipped.
- Always on, or a preference? Winamp had no such stage at all.
- If a limiter: where does it sit relative to the DSP chain and the master
  fade, and does the visualizer tap see pre- or post-limiter samples?
- Does it need a clip indicator in the UI, or is silent protection enough?

**No dither, and truncation, on integer output.** `dasp` does
`(s * 32768.0) as i16`, which rounds toward zero — half an LSB of bias on top
of undithered quantization. Only reached when the device negotiates I16/U16;
on PipeWire here it negotiated F32, so this may never fire in practice.

To work out:
- Is it reachable at all on the platforms that matter? Check what
  `"output stage opened"` logs on Windows/WASAPI and on macOS before building
  anything.
- TPDF dither is the standard answer, but it adds a noise floor that is worse
  than the truncation error on material that never goes near the LSBs.
  Conditional on bit depth?
- Round-to-nearest instead of truncation is nearly free and independent of the
  dither question — worth separating.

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

**Mono fans out to every channel.** `resample.rs` `Mix::MonoFanOut` copies the
one source channel to all output channels, so a mono file on a 5.1 device plays
from the surrounds and the LFE too. Left alone deliberately when the downmix
was rebuilt — it is the mirror of that question and was not part of the ask.

To work out:
- Front L/R only, centre only, or all channels? Each is defensible and they
  sound different.
- Should it reuse the role machinery in `audio/src/channels.rs`? That would
  need the *output* layout, which cpal reports only as a count.

### Stability and cost

**No realtime thread priority.** cpal does not request it and the decoder
thread is an ordinary thread, so a compositor repaint can preempt either. The
`audio_thread_priority` crate handles both platforms.

To work out:
- Which threads — the cpal callback thread, the decoder thread, or both?
- Linux needs RTKit or `CAP_SYS_NICE`; what is the behaviour when the request
  is refused, and should that be visible or silent?
- The dropout counters added in `860dc0f` are the way to tell whether this
  changes anything. Measure first.

**The controller polls every 3 ms while playing.** `audio/src/thread.rs:567`
wakes ~330×/s just to re-check the buffer level. Correct, but a condvar
signalled from the output callback would idle properly.

To work out:
- Signalling from the realtime callback needs care — a plain condvar notify can
  take a lock. An eventfd/futex wake, or a lock-free flag plus a longer timeout,
  may be the safer shape.
- Is the wakeup cost actually measurable on battery? Worth checking before
  touching a path that currently works.

**Two hot spots in the buffer plumbing.** `resample.rs:177` does
`in_buf[c].drain(..CHUNK)` per block, a memmove of the remaining tail per
channel; `InputFeed::pending` is a `VecDeque<f32>` filled per-element via
`extend(tmp.drain(..))`.

To work out:
- A read cursor or a ring for `in_buf` removes the memmove; is the churn worth
  it without a profile saying it matters?
- Profile first — this is guesswork until `perf` says otherwise.

**The resampler is configured for a flexibility it never uses.**
`resample.rs:79` sets `sinc_len: 128`, `oversampling_factor: 128`, `Cubic` —
near the top of `SincFixedIn`'s cost curve — while the ratio is fixed for the
whole track (`max_relative_ratio` is 1.0). rubato 0.16 ships `FftFixedIn`,
which for a fixed rational ratio like 147:160 is much cheaper at comparable
quality.

To work out:
- Confirm the quality claim rather than trusting it: null-test the two against
  the same source, or compare spectra of a swept sine.
- `FftFixedIn` has different latency and block behaviour — check it against the
  EOF flush logic in `Resampler::flush`, which currently trims to exactly
  `in_frames × ratio` and is what makes gapless transitions seamless.
- Keep the sinc path as an option for people who want it, or replace outright?

### Formats

**No Opus, and several others.** `symphonia = { features = ["all"] }` reads as
complete but ships no Opus decoder — the lockfile has mp3, flac, vorbis, aac,
alac, adpcm and pcm, with isomp4/mkv/ogg/riff/caf containers. `.opus` files do
not open at all. Also absent: WavPack, Musepack, APE, WMA, TTA, DSD.

To work out:
- Which of these actually matter for this collection? Opus is the obvious one;
  the rest may be dead weight.
- An external decoder behind a trait, or wait for symphonia? There is a
  long-standing Opus issue upstream.
- `audio/src/decode.rs` assumes one symphonia `FormatReader`; a second decoder
  backend means an abstraction that does not exist yet.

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
