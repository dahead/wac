# WAC — Winamp Clone

A cross-platform audio player (**Linux/Wayland, Windows, macOS**) that loads classic
**Winamp 2.x** `.wsz` skins and reproduces the original interface: the frameless skinned main
window, the 10-band equalizer, the playlist editor, the spectrum/oscilloscope visualizer, and a
separate **AVS** effects-visualizer window.

WAC reads the same `.wsz` skin files Winamp used. A large archive is available from the
**[Winamp Skin Museum](https://skins.webamp.org/)**, and **[webamp.org](https://webamp.org/)** is a
browser-based reimplementation that serves as the reference for the skin format.

<p align="center">
  <img src="docs/screenshot.png" alt="WAC main window, equalizer, and playlist, all skinned with the bundled cyber.wsz skin" width="315">
</p>

---

## Features

- **Skinned UI.** Loads `.wsz` skin archives and renders the five-window layout: main player,
  equalizer, playlist editor, a DSP-plugins panel, and a settings panel.
- **Audio playback** of MP3, FLAC, Ogg/Vorbis, MP4/AAC/ALAC, WAV and AIFF, with play / pause /
  stop / previous / next, a draggable seek bar, and a volume slider, driven by the skin's buttons.
- **Metadata tags.** Reads title / artist / album tags (ID3v1/v2, Vorbis comments, MP4 atoms, …)
  and shows tracks as "Artist – Title", falling back to the file name. Read-only — tags are never
  modified.
- **Multi-track playlist.** Add files or folders, multi-select (Ctrl/Shift-click), reorder by
  dragging, sort, crop, and save/load `.m3u` playlists. Auto-advances through the queue.
- **10-band graphic equalizer** with a preamp and on/off bypass, at Winamp's frequency bands.
- **Visualizer.** A spectrum analyzer and an oscilloscope, colored from the skin's palette. Click
  the display to cycle Spectrum → Scope → Off.
- **AVS visualizer.** A separate Advanced Visualization Studio window with effect-based presets
  (oscilloscope, spectrum, lissajous, spiral, vortex, tunnel — plus loadable `.avs` preset files).
  Cycle presets with `←` / `→`, pick randomly with `r`, and open the scrollable picker with `Tab`.
- **DSP effects.** ~16 built-in effects (gain, bass/treble, overdrive, bitcrusher, echo, chorus,
  flanger, phaser, reverb, compressor, limiter, noise gate, stereo widener, vocal remover, mono),
  plus loading of external `.so` plugins.
- **Skin hot-swap.** Press `s` to cycle through the skins in the folder without restarting.
- **Main display** with a song-title marquee, an elapsed/remaining time toggle, a live bitrate
  (kbps, tracking VBR) and sample-rate (kHz) readout, and mono/stereo and play-state indicators.
- **Double size.** Press `Ctrl`+`D` (or toggle it in the settings panel) to render every window at
  2×.
- **Shade mode** collapses the player to a slim title bar.
- **State persistence.** Volume, EQ settings, visualizer mode, current skin, playlist, and the
  position within the current track are restored on the next launch.

---

## Requirements

- **Linux** desktop running **Wayland** (developed and run on Hyprland; other Wayland compositors
  should work but aren't yet verified — see *Window management* below), **Windows** 10/11, or
  **macOS**. Audio plays through ALSA (Linux), WASAPI (Windows), or CoreAudio (macOS).
- For building from source: a **stable Rust** toolchain (1.95+, edition 2024). On Windows use the
  **MSVC** toolchain — no ALSA/`pkg-config` needed there.

### Build dependencies (Linux)

The audio backend links against ALSA, which requires `pkg-config` and the ALSA development library
at build time:

| Distro            | Install command                              |
|-------------------|----------------------------------------------|
| Arch / Manjaro    | `sudo pacman -S pkgconf alsa-lib`            |
| Debian / Ubuntu   | `sudo apt install pkg-config libasound2-dev` |
| Fedora            | `sudo dnf install pkgconf-pkg-config alsa-lib-devel` |

Without `pkg-config`, the build fails while compiling the ALSA bindings. This is a missing build
dependency, not a code error.

---

## Installing

### From source

```bash
git clone https://codeberg.org/dahead/wac
cd wac

# Build everything (release)
make build          # or: cargo build --release

# Install per-user under ~/.local (binary, default skins, desktop launcher)
make install
```

`make install` places the `wac` binary on your path, downloads the default skins to
`~/.local/share/wac/skins`, and adds a desktop launcher. For a system-wide install, use
`sudo PREFIX=/usr/local make install`. Remove it with `make uninstall`.

### Run without installing

WAC ships with two skins (`skins/cyber.wsz`, `skins/wac.wsz`), so just build and run:

```bash
cargo run -p app
```

For more skins, `make fetch-skins` (or `scripts/fetch-skins.sh`) downloads extra public defaults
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

### Windows

`wac` also builds natively on Windows (audio via WASAPI, rendering via DX12/Vulkan —
no ALSA/`pkg-config` needed). With the Rust **MSVC** toolchain installed, from the repo
root in PowerShell:

```powershell
pwsh scripts/build.ps1      # release build -> target\release\wac.exe
pwsh scripts/package.ps1    # portable zip -> dist\wac-<ver>-x86_64-windows.zip
```

The packaged zip is **run-in-place**: it contains `wac.exe`, the two bundled skins, `demo.mp3`,
and the AVS + MilkDrop visualizer plugins (`vis\avs.dll` / `vis\milkdrop.dll`, auto-loaded from
beside the exe) with both preset sets. Unzip and double-click `wac.exe`. Config lives in
`%APPDATA%\wac\config.toml`; drop extra `.wsz` skins in `skins\` and DSP plugin `.dll`s in
`%APPDATA%\wac\plugins\`.

### macOS

Builds natively (audio via CoreAudio). `scripts/build.sh` / `scripts/package.sh` detect macOS and
produce `dist/wac-<ver>-<arch>-macos.tar.gz`.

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
- **Click the visualizer** to cycle Spectrum → Oscilloscope → Off.
- **Click the Winamp logo** (bottom-right corner) to open the settings panel.
- **Click the Options button** on the main window for its menu (playback, window toggles, skin,
  shade, quit).
- **Click the playlist's ADD / REM / SEL / MISC / LIST buttons** to open their flyout menus — add
  files or folders, remove or crop tracks, change the selection, sort, and save/load playlists.
- In the playlist: **click** to select, **Ctrl/Shift-click** to multi-select, **double-click** to
  play, **drag** to reorder, and **scroll** to navigate. The window is **drag-resizable** from its
  bottom-right corner.

### Keyboard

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
| `.` / `,`      | Seek forward / back 1 second    |
| `+` / `-`      | Seek forward / back 1 second    |
| `R`            | Toggle repeat                   |
| `J`            | Jump to file (type to search the playlist; Enter plays) |
| `S`            | Cycle to the next skin          |
| `Ctrl`+`D`     | Toggle double size              |

---

## Skins

WAC reads the same `.wsz` skin files as Winamp. It ships with two skins (`cyber.wsz` and
`wac.wsz`); for more, run `make fetch-skins` (or `scripts/fetch-skins.sh`) to download public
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

Open the EQ window from the **Options → Equalizer** menu (the Options button on the main window). It provides a preamp, 10 band
sliders (±12 dB), and an **ON** toggle to bypass it. Changes apply immediately.

## DSP plugins

Open **Options → DSP Plugins** for the effects panel. It lists ~16 built-in effects, all disabled by
default. Click one to enable it, drag to reorder the chain, and use the `−`/`+` steppers to adjust
each effect's parameters. Effects are applied after the EQ in the audio chain.

To add an effect, place a compatible `.so` plugin in `~/.config/wac/plugins/`; it is loaded
alongside the built-ins. External plugins implement the `dsp` crate's `DspPlugin` trait and are
exported with its `export_plugin!` macro.

---

## Configuration

WAC stores its state in:

```
~/.config/wac/config.toml
```

This includes volume, EQ settings, visualizer mode, selected skin, the double-size flag, the
playlist, and the position within the current track. It is written on exit and restored on launch;
command-line options (such as `--play`) override the saved values for that session. External DSP
plugins are loaded from `~/.config/wac/plugins/`.

---

## Status and scope

WAC is a v1 release. It plays MP3, FLAC, Ogg/Vorbis, MP4/AAC/ALAC, WAV and AIFF; modern `.wal`
skins and streaming are out of scope for this release.

Open tasks and backlog are in [`TASKS.md`](TASKS.md).

---

## Links

- **[webamp.org](https://webamp.org/)** — browser-based Winamp reimplementation and reference for
  the `.wsz` skin format.
- **[Winamp Skin Museum](https://skins.webamp.org/)** — archive of skins.
- Built with Rust, `winit`, `wgpu`, `symphonia`, `cpal`, and `rustfft`.

WAC is an independent project and is not affiliated with or endorsed by Winamp or its rights
holders.

## License

MIT.
