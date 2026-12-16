# WAC — Winamp Clone

A cross-platform audio player (**Linux/Wayland, Windows, macOS**) that loads classic
**Winamp 2.x** `.wsz` skins and reproduces the original interface: the frameless skinned main
window, the 10-band equalizer, the playlist editor, the spectrum/oscilloscope visualizer, and a
separate visualizer window running **AVS** (Advanced Visualization Studio) or **MilkDrop** —
both reimplemented in Rust as loadable plugins.

WAC reads the same `.wsz` skin files Winamp used. A large archive is available from the
**[Winamp Skin Museum](https://skins.webamp.org/)**, and **[webamp.org](https://webamp.org/)** is a
browser-based reimplementation that serves as the reference for the skin format.

<p align="center">
  <img src="docs/screenshot.png" alt="WAC main window, equalizer, and playlist, all skinned with the bundled cyber.wsz skin" width="315">
</p>

More screenshots (all windows, both bundled skins, MilkDrop): [`SCREENSHOTS.md`](SCREENSHOTS.md).

---

## Features

- **Skinned UI.** Loads `.wsz` skin archives and renders the five-window layout: main player,
  equalizer, playlist editor, a DSP-plugins panel, and a settings panel.
- **Audio playback** of MP3, FLAC, Ogg/Vorbis, Opus, MP4/AAC/ALAC, WAV and AIFF, with play /
  pause / stop / previous / next, a draggable seek bar, and a volume slider, driven by the skin's
  buttons.
- **Metadata tags.** Reads title / artist / album tags (ID3v1/v2, Vorbis comments, MP4 atoms, …)
  and shows tracks as "Artist – Title", falling back to the file name (four title formats are
  selectable in the settings panel). Read-only — tags are never modified.
- **Multi-track playlist.** Add files or folders, multi-select (Ctrl/Shift-click), reorder by
  dragging, sort, crop, save/load portable `.m3u` playlists, and jump-to-file search (`j`).
  Auto-advances through the queue, with shuffle and repeat.
- **10-band graphic equalizer** with a preamp, on/off bypass, the classic preset list (Flat,
  Rock, Techno, …), `.EQF` preset load/save, per-track auto presets, and a response-curve graph
  you can draw on directly.
- **ReplayGain** (off / track / album, with an adjustable preamp).
- **Crossfade and fades.** Track-change crossfade, a separate manual-skip crossfade length,
  fade-in on play, and fade-out on stop/pause — each individually configurable.
- **Output control.** Pick the output device and the output buffer length in the settings panel.
  Devices are listed as the PCMs they really are, so a sound card can be addressed directly
  (`hw:1,0`) rather than only through the system mixer — the row beneath names the hardware each
  one reaches. A device opened directly is written at its own bit depth (24- or 32-bit where it
  offers one), and **SOURCE RATE** reopens it at each track's own sample rate so nothing is
  resampled on the way out. That last one is off by default: it costs a short gap whenever
  consecutive tracks differ in rate, and buys nothing on a device shared with a sound server that
  will resample it back anyway.
- **Clip guard.** A clamp to full scale as the last step before the device, so a hot EQ preamp or
  ReplayGain setting cannot hand the audio server an out-of-range signal. On by default
  (**CLIP GUARD** in the settings panel); when it engages it logs how far past full scale the
  signal went.
- **Dither.** TPDF dither before the conversion to an integer sample format, so quiet passages
  come out as a faint hiss instead of quantization distortion and detail below the last bit
  survives at all. On by default (**DITHER** in the settings panel); it does nothing on a device
  that takes floats, which most do.
- **Visualizer.** A spectrum analyzer (with peak-hold) and an oscilloscope, colored from the
  skin's palette. Click the display to cycle Spectrum → Scope → Off.
- **AVS visualizer.** A pure-Rust reimplementation of Nullsoft AVS 2.81d in a separate window:
  effect-tree presets scripted with the original expression language, loadable `.avs` preset
  files, and an on-screen preset picker.
- **MilkDrop visualizer.** A pure-Rust MilkDrop reimplementation in the same plugin window:
  classic `.milk` presets — including MilkDrop 2 shader presets, whose HLSL runs on the GPU via a
  built-in HLSL→WGSL translator — with preset auto-switching and soft-cut blending. Bundled
  presets included; the ~550 classic presets are one `make fetch-presets` away (the release
  archives ship `fetch-presets.sh` / `fetch-presets.ps1` for the same).
- **DSP effects.** ~16 built-in effects (gain, bass/treble, overdrive, bitcrusher, echo, chorus,
  flanger, phaser, reverb, compressor, limiter, noise gate, stereo widener, vocal remover, mono),
  plus loading of external `.so` plugins.
- **Media keys & MPRIS.** OS-wide media-key hotkeys (Windows / macOS / Linux-X11), and on Linux an
  MPRIS interface on the session bus (`org.mpris.MediaPlayer2.wac`) — this is how Wayland media
  keys, `playerctl`, and desktop applets control the player.
- **Single-instance mode.** A second launch forwards its files to the running player and exits;
  an "enqueue vs play" setting decides what opening a file does.
- **Window snap/dock.** Winamp-style magnetic edge-snapping between the windows (Windows / macOS /
  Linux-X11; inert on Wayland, which forbids client positioning).
- **Skin hot-swap.** Press `s` to cycle through the skins in the folder without restarting.
- **Main display** with a song-title marquee, an elapsed/remaining time toggle, a live bitrate
  (kbps, tracking VBR) and sample-rate (kHz) readout, and mono/stereo and play-state indicators.
- **Double size.** Press `Ctrl`+`D` (or toggle it in the settings panel) to render every window at
  2×.
- **Shade mode** collapses the main window and the EQ to slim title bars (the main shade keeps a
  mini transport + seek bar, the EQ shade mini volume/balance sliders).
- **State persistence.** Volume, EQ settings, visualizer mode, current skin, playlist, window
  layout, and the position within the current track are restored on the next launch.

---

## Requirements

- **Linux** desktop running **Wayland** (developed and run on Hyprland; other Wayland compositors
  should work but aren't yet verified — see *Window management* below), **Windows** 10/11, or
  **macOS**. Audio plays through ALSA (Linux), WASAPI (Windows), or CoreAudio (macOS).
- For building from source: a **stable Rust** toolchain (1.95+, edition 2024), plus **CMake** and
  a **C compiler** — libopus is built from source for Opus playback. On Windows use the **MSVC**
  toolchain — no ALSA/`pkg-config` needed there, but CMake still is.

### Build dependencies (Linux)

The audio backend links against ALSA, which requires `pkg-config` and the ALSA development library
at build time, and builds libopus from source, which requires CMake and a C compiler:

| Distro            | Install command                                            |
|-------------------|------------------------------------------------------------|
| Arch / Manjaro    | `sudo pacman -S pkgconf alsa-lib cmake gcc`                |
| Debian / Ubuntu   | `sudo apt install pkg-config libasound2-dev cmake build-essential` |
| Fedora            | `sudo dnf install pkgconf-pkg-config alsa-lib-devel cmake gcc` |

Without `pkg-config`, the build fails while compiling the ALSA bindings; without CMake, while
compiling libopus. Both are missing build dependencies, not code errors. Neither is needed at
runtime — libopus is linked in.

---

## Installing

### From source

```bash
git clone https://codeberg.org/dahead/wac
cd wac

# Build everything (release)
make build          # or: cargo build --release --workspace

# Install per-user under ~/.local (binary, default skins, desktop launcher)
make install
```

`make install` places the `wac` binary on your path, downloads two public default skins to
`~/.local/share/wac/skins`, adds a desktop launcher, and installs the AVS and MilkDrop visualizer
plugins and their presets under `~/.config/wac/vis/`. It installs what `make build` built; it does
not build itself. For a system-wide install, use `sudo PREFIX=/usr/local make install`.
Remove it with `make uninstall`.

### Run without installing

WAC ships with two skins (`skins/cyber.wsz`, `skins/wac.wsz`), so just build and run:

```bash
cargo run -p app
```

For more skins, `make fetch-skins` downloads extra public defaults
from the Winamp Skin Museum.

### Window management (Linux / tiling compositors)

WAC's windows are frameless and **float by default**, matching how Winamp's separate windows behave.
On a **tiling Wayland compositor** (e.g. **Hyprland**) the single fixed-size windows (main, equalizer,
DSP plugins, settings) are reported as fixed-size and float correctly. The **playlist** is resizable,
so a tiling compositor will *tile* it instead of floating it — this is expected, not a bug.

Two consequences on a tiling compositor, both cosmetic:

- The playlist takes a tile instead of floating. Float it with your compositor's float toggle
  (Hyprland default: `SUPER + V`), or add a window rule, e.g. for Hyprland:

  ```ini
  windowrulev2 = float, title:^(wac.*)$
  ```

- **Shade (mini) mode** for the playlist only collapses visually when the window actually resizes to
  the title-bar height. A tiling compositor won't shrink the tiled playlist, so float it first (the
  fixed windows shade fine). On floating WMs / macOS / Windows this just works.

Wayland hands window geometry to the compositor, and Hyprland marks every toplevel tiled — which
makes a client-set size (double size, shade mode) silently do nothing. Where that happens, WAC
**re-creates the window** at the requested size instead, so `Ctrl`+`D` and shade mode work there
too; the compositor then places the new window itself, since Wayland has no client-set positions
anyway.

### Windows

`wac` runs on Windows (audio via WASAPI, rendering via DX12/Vulkan). `cargo build --release
--workspace` works natively there with the Rust **MSVC** toolchain; the release zip is
cross-compiled on Linux with the mingw-w64 toolchain (Arch: `rustup target add
x86_64-pc-windows-gnu` and `sudo pacman -S mingw-w64-gcc`):

```bash
make package-win    # portable zip -> dist/wac-<ver>-x86_64-windows.zip
```

The packaged zip is **run-in-place**: it contains `wac.exe`, the two bundled skins, `demo.mp3`,
and the AVS + MilkDrop visualizer plugins (`vis\avs.dll` / `vis\milkdrop.dll`, auto-loaded from
beside the exe) with both preset sets. Unzip and double-click `wac.exe`. Config lives in
`%APPDATA%\wac\config.toml`; drop extra `.wsz` skins in `skins\` and DSP plugin `.dll`s in
`%APPDATA%\wac\plugins\`.

### macOS

Builds natively (audio via CoreAudio). `make package` detects macOS and produces
`dist/wac-<ver>-<arch>-macos.tar.gz`; it needs GNU make 3.82 or newer (`brew install make`, then
`gmake package`), since macOS ships 3.81.

---

## Running

```bash
wac                                 # launch with the default skin
wac /path/to/skin.wsz               # launch with a specific skin
wac --play song.mp3                 # queue a file and start playing
wac --play album/ --play extra.mp3  # queue folders and files (repeatable)
```

A `--play` argument (a file or a directory) is added to the playlist and playback starts
immediately. Without `--play`, the playlist from the previous session is restored.

---

## Controls

### Mouse

- **Drag the title bar** to move the window.
- **Click the transport buttons** to play / pause / stop / skip.
- **Drag the volume slider and seek bar** to adjust level and position. While dragging the seek bar,
  the time display previews where the track will resume; it seeks there when you release.
- **Scroll the mouse wheel over the volume slider** to move it: away from you is louder, toward
  you quieter, 5 % per notch (the same step as `↑` / `↓`).
- **Click the visualizer** to cycle Spectrum → Oscilloscope → Off.
- **Click the Winamp logo** (bottom-right corner) to open the settings panel.
- **Click the Options button** on the main window for its menu (playback, window toggles, skin,
  shade, quit).
- **Click the playlist's ADD / REM / SEL / MISC / LIST buttons** to open their flyout menus — add
  files or folders, remove or crop tracks, change the selection, sort, and save/load playlists.
- In the playlist: **click** to select, **Ctrl/Shift-click** to multi-select, **double-click** to
  play, **drag** to reorder, and **scroll** to navigate. The window is **drag-resizable** from its
  bottom-right corner.

### Keyboard (main window)

| Key            | Action                          |
|----------------|---------------------------------|
| `X`            | Play                            |
| `C`            | Pause                           |
| `V`            | Stop                            |
| `B`            | Next track                      |
| `Z`            | Previous track                  |
| `Space`        | Toggle play / pause             |
| `↑` / `↓`      | Volume up / down                |
| `→` / `←`      | Seek forward / back 5 seconds   |
| `.` / `+`      | Seek forward 1 second           |
| `,` / `-`      | Seek back 1 second              |
| `R`            | Toggle repeat                   |
| `J`            | Jump to file (type to search the playlist; Enter plays) |
| `K`            | Open / close the visualizer plugin window (AVS / MilkDrop) |
| `S`            | Cycle to the next skin          |
| `Ctrl`+`D`     | Toggle double size              |

While a menu is open, `↑` / `↓` move the selection, `Enter` invokes it, and `Esc` dismisses.
In the playlist window, `Delete` removes the selected tracks and `Ctrl`+`A` selects all.

### Keyboard (visualizer window)

| Key            | Action                          |
|----------------|---------------------------------|
| `Tab`          | Toggle the on-screen preset picker (`↑` / `↓` select, `Enter` loads) |
| `←` / `→`      | Previous / next preset          |
| `Y` / `U`      | Previous / next preset (classic AVS bindings; `P` / `N` also work) |
| `R` / `Space`  | Random preset                   |
| `Esc`          | Close the picker, leave fullscreen, then close the window |

**Double-click** the visualizer window to toggle borderless fullscreen.

The OS-wide **media keys** (play/pause, stop, next, previous) also control WAC where the platform
allows global key grabs (Windows, macOS, Linux/X11). On Wayland, use MPRIS instead — the
compositor's media keys, `playerctl`, and desktop applets all reach WAC through it.

---

## Skins

WAC reads the same `.wsz` skin files as Winamp. It ships with two skins (`cyber.wsz` and
`wac.wsz`); for more, run `make fetch-skins` to download public
defaults from the **[Winamp Skin Museum](https://skins.webamp.org/)**, where any skin can be
downloaded as a `.wsz` file.

To use a downloaded skin, either:

- launch WAC with it directly — `wac ~/Downloads/skin.wsz`, or
- place it in your skins folder (`~/.local/share/wac/skins` after `make install`) and press `s` in
  the app to cycle through them.

WAC handles common variations in the format: mixed filename casing, skins that nest their files in a
subfolder, and skins that omit optional pieces (it falls back to a rectangular window when a skin
ships no region mask).

---

## Equalizer

Open the EQ window with the main window's **EQ** button or from the **Options → Equalizer** menu.
It provides a preamp, 10 band sliders (±12 dB), and an **ON** toggle to bypass it; changes apply
immediately. You can also draw the response curve directly onto the graph with the mouse.

The **PRESETS** button opens a menu with the classic Winamp presets (Flat, Rock, Techno, …),
**Load file… / Save file…** for `.EQF` preset files, **Save preset for this file** (a per-track
preset stored under `~/.config/wac/eq_presets/`), and **Set as default**. With **AUTO** enabled,
each track change loads that track's saved preset (or the default) automatically.

## Visualizers

The main-window display has a built-in **spectrum analyzer / oscilloscope** — click it to cycle
Spectrum → Scope → Off.

The full visualizers live in a separate window: press `k` (or **Options → Vis Presets**) to open
it. Two plugins ship with WAC, selectable via the settings panel's **VIS PLUGIN** row:

- **AVS** — a reimplementation of Nullsoft Advanced Visualization Studio 2.81d. Bundled `.avs`
  presets are installed on first run; drop more into `~/.config/wac/vis/avs/presets/`.
- **MilkDrop** — a reimplementation of MilkDrop, including MilkDrop 2 shader presets (their HLSL
  is translated to WGSL and runs on the GPU). Presets auto-switch with soft-cut blending. Bundled
  presets are installed on first run; fetch the ~550 classic MilkDrop presets with
  `make fetch-presets` (`make fetch-presets CREAM=1` adds the ~9700 community presets of the
  Cream of the Crop pack; the release archives ship `fetch-presets.sh` / `fetch-presets.ps1`).

Both are ordinary vis plugins (`.so`/`.dll` cdylibs) loaded from `vis/` beside the binary or from
`~/.config/wac/vis/` — third-party plugins implementing the `vis-api` crate's `VisPlugin` trait
load the same way.

## DSP plugins

Open **Options → DSP Plugins** for the effects panel. It lists ~16 built-in effects, all disabled by
default. Click one to enable it, drag to reorder the chain, and use the `−`/`+` steppers to adjust
each effect's parameters. Effects are applied after the EQ in the audio chain.

To add an effect, place a compatible `.so` plugin in `~/.config/wac/plugins/`; it is loaded
alongside the built-ins. External plugins implement the `dsp` crate's `DspPlugin` trait and are
exported with its `export_plugin!` macro.

---

## Configuration

WAC stores its state in `~/.config/wac/config.toml` (Windows: `%APPDATA%\wac`, macOS:
`~/Library/Application Support/wac`). This includes volume, EQ settings, ReplayGain / crossfade /
output options, visualizer mode and plugin, selected skin, the double-size flag, the playlist,
window positions, and the position within the current track. It is written on exit and restored on
launch; command-line options (such as `--play`) override the saved values for that session.

The full layout of the config directory:

```
~/.config/wac/
├── config.toml               # all settings + session state
├── plugins/                  # external DSP plugins (.so / .dll)
├── vis/                      # external visualizer plugins (.so / .dll)
│   ├── avs/presets/          # .avs presets (bundled ones self-seed here)
│   └── milkdrop/
│       ├── presets/          # .milk presets (bundled + fetched packs)
│       └── textures/         # custom preset textures
└── eq_presets/               # per-track EQ presets (<file-stem>.eqf)
```

---

## Status and scope

WAC is a v1 release. It plays MP3, FLAC, Ogg/Vorbis, Opus, MP4/AAC/ALAC, WAV and AIFF; modern
`.wal` skins and streaming are out of scope for this release.

What is still open — known issues and ideas not yet specified — is tracked in
[`docs/TODO.md`](docs/TODO.md).

The audio production path carries its own timing harness, so a change to it can be measured
rather than argued about:

```sh
cargo test --release -p audio -- --ignored --nocapture bench
```

Each line reports a real-time factor — how many seconds of audio one second of CPU produces —
for decoding, resampling, the EQ and the mixer's hand-off buffer, plus the resampler's
distortion floor against the analysis floor of the measurement itself.

---

## Links

- **[webamp.org](https://webamp.org/)** — browser-based Winamp reimplementation and reference for
  the `.wsz` skin format.
- **[Winamp Skin Museum](https://skins.webamp.org/)** — archive of skins.
- Built with Rust, `winit`, `wgpu`, `symphonia`, `cpal`, `rustfft`, and `rubato`.

WAC is an independent project and is not affiliated with or endorsed by Winamp or its rights
holders.

## License

MIT. Binaries statically link libopus (BSD-3-Clause), built from source for Opus playback.
