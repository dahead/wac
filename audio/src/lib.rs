//! Audio engine (phase: Playback, then Tone, Spectrum).
//!
//! Decodes MP3 via `symphonia` into a ring buffer feeding `cpal` output on a
//! dedicated audio thread. Hosts the 10-band biquad EQ and the FFT/PCM tap that
//! drives the visualizer. Chain order: decode → EQ → DSP plugins → output.
