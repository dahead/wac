# wac v0.1.0

A Linux-native, Wayland-first **Winamp 2.x clone**: an audio player that loads classic
`.wsz` skins and reproduces Winamp's frameless skinned UI, EQ, playlist, and visualizer.
Built with Rust · winit · wgpu · symphonia · cpal · rustfft.

## Features

- **Five windows** — main, EQ, playlist, DSP-plugins prefs, and a settings panel — driven by
  classic `.wsz` skins (ships with `cyber.wsz` + `wac.wsz`).
- **Multi-format decoding** — MP3, FLAC, Ogg/Vorbis, MP4/AAC/ALAC, WAV, AIFF, with metadata
  tags (ID3, Vorbis comments, MP4 atoms).
- **Playlist** — multi-selection, drag-to-reorder, sort/crop, `.m3u` save/load, per-track and
  total durations, auto-advance.
- **10-band EQ** with `.EQF` preset load/save and a response-curve graph.
- **Visualizers** — built-in spectrum + oscilloscope, plus a separate **AVS effects window**
  (loadable vis plugin) with bundled presets and runtime preset switching.
- **DSP host** — ~16 built-in effects (gain, EQ shelves, overdrive, bitcrusher, echo, chorus,
  flanger, phaser, reverb, compressor, limiter, noise gate, stereo widener, vocal remover,
  mono) plus external plugin support.
- Winamp-parity audio/UX: ReplayGain, output-device selection, crossfade + fade-in/out, title
  formats, window snap/dock, single-instance mode, OS-wide media keys, double-size & shade
  modes, skin hot-swap, config persistence.

## Downloads

| Platform | Archive |
| --- | --- |
| Linux (x86_64) | `wac-0.1.0-x86_64-linux.tar.gz` |
| Windows (x86_64) | `wac-0.1.0-x86_64-windows.zip` |

Both are **run-in-place** — no installation. Each archive bundles the binary, the two default
skins, a demo track, the AVS visualizer plugin + presets, and an example DSP plugin.

### Linux
Requires a Wayland session and ALSA at runtime. Extract and run:
```
tar xzf wac-0.1.0-x86_64-linux.tar.gz
cd wac-0.1.0-x86_64-linux
./wac
```

### Windows
Extract the zip and double-click `wac.exe` (or `.\wac.exe skins\cyber.wsz`).

> Note: the Windows build is **cross-compiled on Linux** (`x86_64-pc-windows-gnu`). It builds
> as a valid PE32+ executable but has not been functionally tested on real Windows yet.

On first launch (empty playlist) the bundled `demo.mp3` is queued automatically — press play to
test audio + the visualizer.
