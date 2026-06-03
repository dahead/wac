# Feature Gap Analysis — WAC vs. Winamp 2.x / Webamp

Behavior/feature comparison (not click regions — see `DIFF-REGIONS.md` for those). WAC status
verified by reading `app/`, `audio/`, `dsp/`, `skin/`. "Winamp 2.x" = the classic player's stock
behavior (some items it only did via bundled plugins, noted as such).

Legend: ✅ implemented · ❌ missing · ⚠️ partial · 🚫 out of scope (v1).

_Generated 2026-06-03; updated 2026-06-04 after the shade-interactivity, window-persistence,
DSP-param, EQ-graph-draw, and docking commits._

## Playback

| Feature | Winamp 2.x | WAC | Notes |
|---|---|---|---|
| MP3 / FLAC / Ogg / AAC-MP4 / WAV / AIFF | ✅ | ✅ | symphonia (`audio/src/decode.rs`) |
| Play / pause / stop / next / prev | ✅ | ✅ | |
| Seek (bar + keys) | ✅ | ✅ | seek-on-release, `±5s` arrows, `±1s` `,`/`.`/`-`/`+` |
| Volume | ✅ | ✅ | |
| Auto-advance, shuffle, repeat | ✅ | ✅ | repeat = whole-list (Winamp parity) |
| Balance / pan | ✅ | ✅ | slider pans the output (engine L/R gain) |
| Gapless playback | ✅ | ✅ | decoder flows into the pre-queued next track |
| Crossfade | plugin | ❌ | Winamp needed a plugin too |
| ReplayGain | plugin/later | ✅ | reads `REPLAYGAIN_TRACK_GAIN`, toggle in settings |
| Live kbps (VBR) + kHz readout | ✅ | ✅ | |

## Equalizer

| Feature | Winamp 2.x | WAC | Notes |
|---|---|---|---|
| 10-band + preamp + on/off | ✅ | ✅ | RBJ biquads (`audio/src/eq.rs`) |
| Built-in presets | ✅ | ✅ | 18 presets |
| `.EQF` load / save | ✅ | ✅ | `app/src/eqf.rs` |
| Response-curve graph (render) | ✅ | ✅ | drawn in the graph area |
| **Graph click-to-draw** | ✅ | ✅ | click/drag the graph to draw band gains |
| Auto preset (per-track) | ✅ | ⚠️ | AUTO button + state implemented; the preset-lookup behavior is a deferred no-op placeholder |

## Playlist

| Feature | Winamp 2.x | WAC | Notes |
|---|---|---|---|
| Add file / folder (recursive) | ✅ | ✅ | |
| Remove / crop / clear | ✅ | ✅ | |
| Select all / none / invert | ✅ | ✅ | |
| Multi-select (Ctrl/Shift) | ✅ | ✅ | |
| Drag-reorder | ✅ | ✅ | `main.rs:2808` |
| `.m3u` load / save | ✅ | ✅ | EXTM3U |
| Total running time | ✅ | ✅ | shown bottom-right |
| **Sort** | by title/file/path/random/reverse | ⚠️ | WAC sorts **by title only** |
| **`.pls` load / save** | ✅ | ❌ | only `.m3u` |
| **Add URL / stream** | ✅ | ❌ | menu item exists but is a no-op |
| **File-info dialog (visual)** | ✅ | ❌ | MISC→File Info only logs to trace |
| Jump-to-file (J) | ✅ | ✅ | incremental playlist search (type → first match) |
| Scrollbar drag | ✅ | ✅ | draggable thumb on the right edge |

## Visualizer

| Feature | Winamp 2.x | WAC | Notes |
|---|---|---|---|
| Spectrum analyzer | ✅ | ✅ | rustfft, viscolor palette |
| Oscilloscope | ✅ | ✅ | |
| Off | ✅ | ✅ | click vis area to cycle |
| Peak-hold dots | ✅ | ✅ | |
| **Playlist mini-vis** | ✅ | ❌ | main window only |
| **AVS (Advanced Vis Studio)** | plugin | 🚫 | out of scope |

## Metadata

| Feature | Winamp 2.x | WAC | Notes |
|---|---|---|---|
| Read ID3v1/v2, Vorbis, MP4 tags | ✅ | ✅ | shows "Artist – Title", filename fallback |
| Marquee title scroll | ✅ | ✅ | |
| **Tag editing (write)** | ✅ | ❌ | read-only |

## DSP / plugins

| Feature | Winamp 2.x | WAC | Notes |
|---|---|---|---|
| DSP effect host + chain | ✅ | ✅ | 16 built-ins, post-EQ |
| External plugin loading | ✅ (`.dll`) | ✅ | `.so`/`.dll` from the user plugin dir |
| Reorder + per-param UI | ✅ | ✅ | drag + −/+ steppers |
| **DSP param persistence** | ✅ | ✅ | chain order + enabled + param values restored on launch |
| **Input/output plugin selection** | ✅ | 🚫 | fixed decoder (symphonia) + output (cpal) |
| **Gen / general plugins** | ✅ | 🚫 | skin/DSP only |

## Skins

| Feature | Winamp 2.x | WAC | Notes |
|---|---|---|---|
| `.wsz` load (BMP atlas, region.txt, viscolor, pledit) | ✅ | ✅ | case-insensitive, nested, missing-asset fallback |
| Hot-swap (`s`) | ✅ | ✅ | |
| Region-shaped window | ✅ | ✅ | polygon mask + hit-rejection |
| Double-size (2×) | ✅ | ⚠️ | works; `Ctrl+D` broken on macOS (see `TODO.md`) |
| **Custom cursors (`.cur`)** | ✅ | ❌ | skin cursors not loaded |
| **Modern `.wal` skins** | (5.x) | 🚫 | out of scope |

## Windows / UI

| Feature | Winamp 2.x | WAC | Notes |
|---|---|---|---|
| Main / EQ / playlist windows | ✅ | ✅ | |
| Shade modes (all three) | ✅ | ✅ | main shade has mini transport + seek bar; EQ shade has mini volume/balance; playlist shade shows title+time (matches Winamp). Playlist shade needs the window to actually resize — tiling WMs like Hyprland won't shrink the resizable playlist; fine when floated |
| Context menus | right-click | ⚠️ | WAC drives menus from **GUI buttons** (Options + playlist buttons), not right-click — by design |
| **Window edge-snapping / docking** | ✅ | ⚠️ | magnetic snap + group-move on Windows/macOS/Linux-X11 (`dock.rs`, unit-tested geometry; live-unverified on Win/macOS); **no-op on Wayland**, which forbids client-set positions |
| **Window state/position persistence** | ✅ | ✅ | which windows are open + their positions restored per OS (positions are X11/Win/macOS only — Wayland forbids them); first run uses Winamp's stacked layout, no DSP |
| Always-on-top | ✅ | ✅ | clutter-bar `A`; winit window level on Win/macOS/X11, no-op on Wayland (logs how to pin via the compositor); applied to newly opened windows; persisted |
| **Minimize-to-tray** | ✅ | ❌ | minimize button just minimizes the window |
| **Global hotkeys** | ✅ | ❌ | keys work only when focused |

## Misc / dialogs

| Feature | Winamp 2.x | WAC | Notes |
|---|---|---|---|
| Config persistence | ✅ | ✅ | volume, balance, EQ (+auto), ReplayGain, vis, skin, playlist, resume position, double-size, always-on-top, **open-window set + per-OS positions, DSP chain (order/enabled/params)** |
| `--play` / `--skin` CLI | n/a | ✅ | plus headless `--probe`/`--selftest`/`--shot*` |
| **Jump-to-time dialog** | ✅ | ❌ | (seek bar + keys cover most of it) |
| **Add-URL / streaming** | ✅ | ❌ | local files only |
| **Mini-browser** | ✅ | 🚫 | |
| **Video / CD audio** | ✅ | 🚫 | audio files only |

## Highest-value gaps (suggested priority)

The earlier leaders (balance/pan, gapless, ReplayGain, scrollbar, playlist shade, clutter bar,
jump-to-file, always-on-top) plus the latest batch — shade-mode transport/seek + EQ-shade
volume/balance, window state/position persistence, per-OS always-on-top, DSP param persistence,
EQ graph click-to-draw, and Win/macOS/X11 window docking — are now done. What's left, roughly ranked:

1. **Visual file-info dialog** (MISC→File Info only logs today) + **richer playlist sorting**
   (filename/path/random/reverse; WAC sorts by title only).
2. **`.pls` playlist support** — small, self-contained win.
3. The **EQ AUTO preset behavior** (button + state exist; the per-track preset lookup is a stub).
4. **Tag editing**, **add-URL/streaming**, **playlist mini-visualizer**, **custom skin cursors**.
5. Crossfade, minimize-to-tray, global hotkeys (Winamp often via plugins/OS integration).
6. **Live-verify window docking on Windows/macOS** (geometry unit-tested; integration unrun there).

See `DIFF-REGIONS.md` for the exact coordinates of each remaining region.
