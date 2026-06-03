# Feature Gap Analysis — WAC vs. Winamp 2.x / Webamp

Behavior/feature comparison (not click regions — see `DIFF-REGIONS.md` for those). WAC status
verified by reading `app/`, `audio/`, `dsp/`, `skin/`. "Winamp 2.x" = the classic player's stock
behavior (some items it only did via bundled plugins, noted as such).

Legend: ✅ implemented · ❌ missing · ⚠️ partial · 🚫 out of scope (v1).

_Generated 2026-06-03._

## Playback

| Feature | Winamp 2.x | WAC | Notes |
|---|---|---|---|
| MP3 / FLAC / Ogg / AAC-MP4 / WAV / AIFF | ✅ | ✅ | symphonia (`audio/src/decode.rs`) |
| Play / pause / stop / next / prev | ✅ | ✅ | |
| Seek (bar + keys) | ✅ | ✅ | seek-on-release, `±5s` arrows, `±1s` `,`/`.`/`-`/`+` |
| Volume | ✅ | ✅ | |
| Auto-advance, shuffle, repeat | ✅ | ✅ | repeat = whole-list (Winamp parity) |
| **Balance / pan** | ✅ | ❌ | no balance control or pan in the engine |
| **Gapless playback** | ✅ | ❌ | small gap between tracks |
| Crossfade | plugin | ❌ | Winamp needed a plugin too |
| **ReplayGain** | plugin/later | ❌ | no loudness normalization |
| Live kbps (VBR) + kHz readout | ✅ | ✅ | |

## Equalizer

| Feature | Winamp 2.x | WAC | Notes |
|---|---|---|---|
| 10-band + preamp + on/off | ✅ | ✅ | RBJ biquads (`audio/src/eq.rs`) |
| Built-in presets | ✅ | ✅ | 18 presets |
| `.EQF` load / save | ✅ | ✅ | `app/src/eqf.rs` |
| Response-curve graph (render) | ✅ | ✅ | drawn in the graph area |
| **Graph click-to-draw** | ✅ | ❌ | can't drag on the graph to set bands |
| **Auto preset (per-track)** | ✅ | ❌ | no Auto button / behavior |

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
| **Jump-to-file (J)** | ✅ | ❌ | no incremental-search jump |
| **Scrollbar drag** | ✅ | ❌ | wheel-scroll only |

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
| **DSP param persistence** | ✅ | ❌ | only enabled/disabled state is saved |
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
| Shade modes (all three) | ✅ | ⚠️ | main + EQ shade full; **playlist shade lacks the track/time mini-display** |
| Context menus | right-click | ⚠️ | WAC drives menus from **GUI buttons** (Options + playlist buttons), not right-click — by design |
| **Window edge-snapping / docking** | ✅ | 🚫 | Wayland blocks global window coords (project constraint) |
| **Always-on-top** | ✅ | ❌ | |
| **Minimize-to-tray** | ✅ | ❌ | minimize button just minimizes the window |
| **Global hotkeys** | ✅ | ❌ | keys work only when focused |

## Misc / dialogs

| Feature | Winamp 2.x | WAC | Notes |
|---|---|---|---|
| Config persistence | ✅ | ✅ | volume, EQ, vis, skin, playlist, resume position, double-size |
| `--play` / `--skin` CLI | n/a | ✅ | plus headless `--probe`/`--selftest`/`--shot*` |
| **Jump-to-time dialog** | ✅ | ❌ | (seek bar + keys cover most of it) |
| **Add-URL / streaming** | ✅ | ❌ | local files only |
| **Mini-browser** | ✅ | 🚫 | |
| **Video / CD audio** | ✅ | 🚫 | audio files only |

## Highest-value gaps (suggested priority)

1. **Balance slider + audio pan** — visible missing main-window control (region `#balance`).
2. **Playlist scrollbar** — usability gap on long playlists.
3. **Playlist shade mini-display** — finish shade-mode parity.
4. **EQ Auto + graph click-to-draw** — completes the EQ window.
5. **Visual file-info dialog** + **richer sorting** (filename/path/random/reverse).
6. **`.pls` playlist support** and **DSP param persistence** — small, self-contained wins.
7. **Clutter bar (O/A/I/D/V)** — cosmetic/region completeness.

See `DIFF-REGIONS.md` for the exact coordinates of each missing region.
