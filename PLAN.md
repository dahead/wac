> **Historical document.** This is the original pre-project milestone sketch, kept
> for reference. All milestones shipped long ago and several "out of scope" items
> (non-MP3 formats, five windows, MilkDrop/AVS plugin visualizers, Windows/macOS
> builds) have since been implemented. See `README.md` for what the app does today
> and `TASKS.md` for the live backlog.

Winamp-Skinned MP3 Player — Plan
Stack: Rust · winit · wgpu · symphonia · cpal
Milestones

Skeleton — winit + wgpu on Wayland, renders a test quad.
Skin loader — unzip .wsz, parse BMPs (image), parse region.txt / pledit.txt / viscolor.txt. Upload sprites as wgpu textures.
Main window — frameless 275×116, sprite-blit pipeline, region-polygon hit-testing, drag via Window::drag_window().
Audio — symphonia decodes MP3 → ring buffer → cpal output. Play/pause/seek/volume wired to skin buttons.
EQ + playlist windows — two more winit windows, same pipeline. Edge-snapping bookkeeping. 10-band biquad EQ in audio thread.
Visualizer — tap PCM buffer, rustfft for spectrum, raw samples for scope, palette from viscolor.txt.
DSP plugins — define a DspPlugin trait (process(&mut [f32], sample_rate)), load .so files via libloading from ~/.config/wac/plugins/, insert into audio chain post-EQ. Ship a built-in plugin or two (gain, simple reverb) as reference. Plugin list UI in the prefs window.
Polish — bitmap fonts (numbers.bmp, text.bmp), marquee scroll, shade mode, skin hot-swap, config persistence.

Crates
app/      event loop, glue
skin/     .wsz parsing, sprite atlas
render/   wgpu pipeline, sprite batcher
audio/    symphonia + cpal + EQ + FFT tap
dsp/      plugin trait, loader, built-ins
Key deps
winit · wgpu · image · zip · symphonia · cpal · rustfft · libloading · tracing
Wayland notes

No absolute positioning — use xdg-positioner for EQ/playlist relative to main.
with_decorations(false) + with_transparent(true); transparent pixels outside region polygon shape the window.
Test on Mutter, KWin, Sway.

References

Webamp source — best reference for skin format quirks.
Winamp Skin Museum — test corpus.

Out of scope (v1)
Modern .wal skins, streaming, non-MP3 formats.
