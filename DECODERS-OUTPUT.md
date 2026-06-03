# Audio backend options — decoders & output (Rust)

What WAC uses today and what it *could* use instead, if we ever want more formats
(WMA, Musepack, streaming…) or a different output path. **No change is proposed
here** — this is a reference for the "what else is out there" question.

WAC today: **decode = [Symphonia](https://github.com/pdeljanov/Symphonia)**,
**output = [cpal](https://github.com/RustAudio/cpal)** (`decode → resample → EQ →
DSP → cpal`, see `audio/src/lib.rs`). Both are pure-Rust and cross-platform,
which is why they were chosen.

## Decoders (the "read a file → PCM" half)

| Library | Type | Formats | Notes |
|---|---|---|---|
| **Symphonia** *(current)* | pure Rust | MP3, AAC, ALAC, FLAC, Vorbis, WAV, AIFF, Ogg/MKV/ISO-MP4 containers | MPL-2.0. Read-only (no encoding). ~±15% of FFmpeg's decode speed. No patent-encumbered or exotic formats (no WMA/Musepack/APE/Opus-in-some-containers). |
| **FFmpeg** via [`ffmpeg-next`](https://github.com/zmwangx/rust-ffmpeg) / [`ac-ffmpeg`](https://github.com/angelcam/rust-ac-ffmpeg) / [`rusty_ffmpeg`](https://github.com/CCExtractor/rusty_ffmpeg) | C bindings | basically everything (WMA, APE, Opus, Musepack, video…) | Widest coverage + network/streaming. Cost: a C build dep, larger binary, LGPL/GPL licensing care, `unsafe` FFI. |
| **GStreamer** via [`gstreamer-rs`](https://gitlab.freedesktop.org/gstreamer/gstreamer-rs) | C framework bindings | plugin-dependent (very wide) | A whole pipeline framework (decode + resample + output + effects). Heavy system dependency; overkill unless we adopt its pipeline wholesale. |
| Format-specific pure-Rust: [`claxon`](https://github.com/ruuda/claxon) (FLAC), [`lewton`](https://github.com/RustAudio/lewton)/`vorbis-rs` (Vorbis), [`hound`](https://github.com/ruuda/hound) (WAV), [`symphonia` submodules], [`audiopus`](https://github.com/lakelezz/audiopus)/`opus` (Opus) | mostly pure Rust | one format each | What rodio optionally swaps in per-format. Smaller/simpler than Symphonia but you assemble them yourself; no unified demux layer. |
| [`minimp3-rs`](https://github.com/germangb/minimp3-rs), [`mp3-rs`] | C binding / Rust | MP3 only | Lighter MP3 path; Symphonia already covers MP3. |

## Output (the "PCM → speakers" half)

| Library | Layer | Platforms | Notes |
|---|---|---|---|
| **cpal** *(current)* | low-level device I/O | ALSA (Linux), WASAPI (Windows), CoreAudio (macOS), AAudio (Android), WASM | Pure Rust, minimal. We own the mixing/ring-buffer/callback (which we already do). |
| [`rodio`](https://github.com/RustAudio/rodio) | high-level, **built on cpal** | same as cpal | Sources/mixing/volume/seek/Symphonia decode out of the box. Could replace a lot of `audio/`'s hand-rolled engine — but we'd give up some control over the exact `decode→resample→EQ→DSP` chain. |
| [`sdl2`](https://github.com/Rust-SDL2/rust-sdl2) audio | mid-level | SDL-supported (very broad) | Pulls in SDL2; handy if we ever used SDL for windowing too (we don't — we use winit). |
| [`portaudio-rs`](https://github.com/RustAudio/rust-portaudio) | mid-level | PortAudio's set | C dependency; mature but less idiomatic. |
| Platform-direct: [`alsa`](https://github.com/diwic/alsa-rs) (Linux), [`wasapi`](https://github.com/HEnquist/wasapi-rs) (Windows), [`coreaudio-rs`](https://github.com/RustAudio/coreaudio-rs) (macOS), [`libpulse-binding`](https://github.com/jnqnfe/pulse-binding-rust) (PulseAudio), [`jack`](https://github.com/RustAudio/rust-jack) (JACK), [`pipewire-rs`](https://gitlab.freedesktop.org/pipewire/pipewire-rs) (PipeWire) | lowest level | one backend each | Maximum control per-platform (e.g. JACK/PipeWire for pro-audio routing), at the cost of writing/maintaining N backends. cpal already abstracts most of these. |

## Takeaway

- **Symphonia + cpal is the right pure-Rust default** for a Winamp clone and is
  why WAC uses them: no C toolchain, permissive-enough licenses, all the major
  consumer formats.
- The realistic upgrade if we ever need **more formats or network streaming** is
  **FFmpeg bindings** (accept a C dep + licensing care) — or selectively add a
  pure-Rust codec crate (e.g. Opus) for a single missing format.
- The realistic simplification if we ever want **less custom engine code** is
  **rodio** (it sits on cpal and already integrates Symphonia), trading some
  control over the exact DSP chain ordering.
