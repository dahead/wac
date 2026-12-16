# wac v0.2.0

A **Winamp 2.x clone** for Linux (Wayland), Windows and macOS: an audio player that loads
classic `.wsz` skins and reproduces Winamp's frameless skinned UI, EQ, playlist and
visualizers. Built with Rust · winit · wgpu · symphonia · cpal.

## What's new since v0.1.0

- **MilkDrop visualizer** — a new pure-Rust MilkDrop plugin beside AVS, including
  MilkDrop 2 shader presets (HLSL translated to WGSL, run on the GPU), preset auto-switching
  with soft-cut blending, and an on-screen preset picker (`Tab`).
- **AVS** — many more effects ported (Movement, Picture, Text, Custom BPM, AVI playback, …),
  closer to the original 2.81d rendering.
- **Opus playback** through libopus.
- **Audio output** — the device picker lists the machine's real outputs (PipeWire/PulseAudio
  sinks on Linux); the device is opened at the track's own sample rate and bit depth, with
  dithering on the integer path; fewer dropouts; EQ sliders now deliver the dB they show.
- **MPRIS** on Linux — Wayland media keys, `playerctl` and desktop applets control wac.
- **Mouse wheel over the volume slider** moves it (5 % per notch).
- Double size and shade mode now work on tiling Wayland compositors (the window is
  re-created at the new size), plus many playlist, menu, docking and skin fixes.

## Downloads

| Platform | Archive |
| --- | --- |
| Linux (x86_64) | `wac-0.2.0-x86_64-linux.zip` |
| Windows (x86_64) | `wac-0.2.0-x86_64-windows.zip` |

Both are **run-in-place** — no installation. Each archive bundles the binary, the two default
skins, a demo track, and the AVS + MilkDrop visualizer plugins with their presets.

### Linux
Requires a Wayland session and ALSA at runtime. Extract and run:
```
unzip wac-0.2.0-x86_64-linux.zip
cd wac-0.2.0-x86_64-linux
./wac
```

### Windows
Extract the zip and double-click `wac.exe` (or `.\wac.exe skins\cyber.wsz`).

> Note: the Windows build is **cross-compiled on Linux** (`x86_64-pc-windows-gnu`). It is a
> valid PE32+ executable but has not been functionally tested on real Windows.

On first launch (empty playlist) the bundled `demo.mp3` is queued automatically — press play to
test audio and the visualizer.

Checksums: `SHA256SUMS`.
