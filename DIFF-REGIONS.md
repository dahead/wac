# Region Gap Analysis — WAC vs. Winamp 2.x / Webamp

Clickable / interactive **regions** (hotspots) per window, comparing WAC against the classic Winamp
2.x layout. Authoritative source for region names and coordinates: Webamp's per-window CSS
(`packages/webamp/css/{main-window,equalizer-window,playlist-window}.css`) — the same Webamp
source-of-truth this repo uses for sprite tables. WAC status verified by reading the `hit_test`
functions in `app/src/{main_window,eq_window,playlist_window,prefs_window,settings_window}.rs`.

Legend: ✅ implemented · ❌ missing · ⚠️ partial. Coordinates are skin-space pixels (`left, top,
width, height`) from the standard 2.x layout; they are identical on every 2.x skin.

_Generated 2026-06-03._

## Main window (275×116)

| Region (Webamp id) | Coords | Winamp 2.x | WAC | Notes |
|---|---|---|---|---|
| Title bar drag (`#title-bar`) | full top | ✅ | ✅ | `drag_window()` |
| Options menu (`#option-context`) | 6,3 | ✅ | ✅ | drops the Options text menu |
| Minimize (`#minimize`) | 244,3 | ✅ | ✅ | |
| Shade (`#shade`) | 254,3 | ✅ | ✅ | collapses to title bar |
| Close (`#close`) | 264,3 | ✅ | ✅ | |
| Prev / Play / Pause / Stop / Next | 16–134,88 | ✅ | ✅ | transport row |
| Eject (`#eject`) | 136,89 | ✅ | ✅ | opens file dialog |
| Shuffle / Repeat | 164,89 / 210,89 | ✅ | ✅ | 4-state latching sprites |
| EQ toggle / PL toggle | 219,58 / 242,58 | ✅ | ✅ | open/close aux windows |
| Volume slider (`#volume`) | 107,57,68,13 | ✅ | ✅ | drag |
| Position / seek (`#position`) | 16,72,248,10 | ✅ | ✅ | seek-on-release + scrub preview |
| Visualizer area | 24,43,76,16 | ✅ | ✅ | click cycles Spectrum→Scope→Off |
| Time display (toggle elapsed/remaining) | 36,26,63,13 | ✅ | ✅ | |
| Song-title marquee (`#marquee`) | 111,24,153,9 | ✅ | ✅ | click-drag scrubs the marquee |
| Winamp logo / about (`#about`) | 253,91,13,15 | ✅ | ✅ | **WAC: opens settings panel** (Winamp: About) |
| **Balance slider (`#balance`)** | **177,57,38,13** | ✅ | ❌ | no L/R balance control anywhere (audio engine has no pan) |
| **Clutter bar O/A/I/D/V (`#clutter-bar`)** | **10,22,8,43** | ✅ | ❌ | options/always-on-top/info/double/vis-opts mini-buttons |
| **Work indicator (`#work-indicator`)** | top-left | ✅ | ❌ | the "busy/loading" blink; minor |
| Mono / Stereo indicators | 212,41 / 239,41 | display-only | display-only | not a hotspot in either |

**Main shade mode:** title + mini-time, shade/close buttons, double-click-to-unshade — ✅ in WAC.

## Equalizer window (275×116)

| Region (Webamp id) | Coords | Winamp 2.x | WAC | Notes |
|---|---|---|---|---|
| Title bar drag | full top | ✅ | ✅ | |
| On / off (`#on`) | 14,18,26,12 | ✅ | ✅ | EQ bypass |
| Presets button + menu (`#presets`, `#presets-context`) | 217,18 | ✅ | ✅ | 18 built-ins + `.EQF` load/save |
| Close (`#equalizer-close`) | 264,3 | ✅ | ✅ | |
| Shade (`#equalizer-shade`) | 254,3 | ✅ | ✅ | |
| Preamp slider (`#preamp`) | 21,38 | ✅ | ✅ | ±12 dB |
| 10 band sliders (`#band-60` … `#band-16000`) | 78+,38 | ✅ | ✅ | ±12 dB each |
| Response-curve graph | 86,17,113,19 | ✅ | ⚠️ | WAC **renders** the curve but it is **not click-to-draw**; Winamp lets you drag on the graph to set the bands |
| **Auto (`#auto`)** | **40,18,32,12** | ✅ | ❌ | auto-load a per-track preset; no button and no behavior |

**EQ shade mode:** shade/close + drag — ✅ in WAC.

## Playlist window (resizable, ≥275×116)

| Region (Webamp id) | Coords | Winamp 2.x | WAC | Notes |
|---|---|---|---|---|
| Title bar drag (`#playlist-window`) | full top | ✅ | ✅ | |
| Close (`#playlist-close-button`) | top-right | ✅ | ✅ | |
| Shade (`#playlist-shade-button`) | top-right | ✅ | ✅ | |
| ADD / REM / SEL / MISC / LIST menus | bottom strip | ✅ | ✅ | flyout menus |
| Track rows: select / Ctrl+Shift multi-select / double-click play / **drag-reorder** | list area | ✅ | ✅ | reorder at `main.rs:2808` |
| Resize grip (`#playlist-resize-target`) | bottom-right 18×18 | ✅ | ✅ | |
| Mini transport (prev/play/pause/stop/next/eject) | bottom-right | ✅ | ✅ | |
| Total-time readout | bottom-right box | ✅ | ✅ | `playlist_window.rs:338` |
| **Scrollbar (`#playlist-scroll-up-button` / `-down-button` + thumb)** | right edge, 8px | ✅ | ❌ | WAC scrolls by mouse wheel only; no draggable scrollbar |
| **Shade-mode mini-display (`#playlist-shade-time`, `#playlist-shade-track-title`)** | shade bar | ✅ | ❌ | WAC's playlist shade is a bare title bar (no track/time) |
| Playlist mini-visualizer | — | (skin-dependent) | ❌ | no vis in the playlist window |

## WAC-only windows (no Winamp 2.x region map)

| Window | Regions | Notes |
|---|---|---|
| DSP plugins (`prefs_window.rs`) | plugin list (select/toggle/drag-reorder), per-param −/+ steppers, close, title drag | Non-skinned panel; WAC's take on Winamp's DSP/Effect plugin host UI |
| Settings (`settings_window.rs`) | rows for volume ±, EQ, shuffle, repeat, visualizer, time mode, double-size, skin, DSP; close, title drag | Non-skinned; opened by the Options menu **and the Winamp logo** |

## Summary of missing regions

1. **Balance slider** (main, `177,57,38,13`) — and the underlying audio pan it implies.
2. **Clutter bar** O/A/I/D/V (main, `10,22,8,43`).
3. **Work/busy indicator** (main) — minor.
4. **EQ Auto button** (`40,18,32,12`) + auto-preset behavior.
5. **EQ graph click-to-draw** (graph is drawn but inert).
6. **Playlist scrollbar** (up/down buttons + draggable thumb).
7. **Playlist shade mini-display** (track title + time in the collapsed bar).

See `DIFF-FEATURES.md` for behavior-level gaps (formats, streaming, ReplayGain, tag editing, etc.).
