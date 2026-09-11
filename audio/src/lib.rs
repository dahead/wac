//! Audio engine (phase: Playback, then Tone, Spectrum).
//!
//! Decodes MP3 via `symphonia` into a ring buffer feeding `cpal` output on a
//! dedicated decoder thread. Chain order: decode → resample (windowed-sinc) →
//! EQ → DSP plugins → buffer → output. The visualizer PCM tap reads from the
//! output callback.
//!
//! [`AudioEngine`] lives on the UI thread and sends [`Command`]s to the decoder
//! thread; volume is a lock-free atomic read directly by the output callback.

#[cfg(test)]
mod bench;
mod channels;
mod decode;
mod engine;
mod eq;
mod opus;
mod output;
mod resample;
mod shared;
/// The sound server's sink list (Linux only; see the module docs).
#[cfg(target_os = "linux")]
mod sinks;
mod thread;
mod viz;

pub use eq::{BANDS as EQ_BANDS, FREQS as EQ_FREQS, GAIN_DB_RANGE as EQ_GAIN_DB_RANGE};
pub use viz::{Analyzer, VisAnalyzer};

pub use decode::{DecodeError, DecodeStats, TrackMeta, duration_secs, probe, read_meta};
pub use dsp::Param;
pub use engine::{AudioEngine, AudioError, CallbackTiming, DspInit};
pub use output::OutputDevice;

#[cfg(test)]
mod tests {
    use crate::shared::Shared;

    #[test]
    fn balance_pans_to_the_correct_channel() {
        use crate::shared::RELAXED;
        let s = Shared::new(44_100, 2);
        s.balance_bits.store((-1.0f32).to_bits(), RELAXED);
        assert_eq!(s.channel_gains(), (1.0, 0.0)); // full left
        s.balance_bits.store(1.0f32.to_bits(), RELAXED);
        assert_eq!(s.channel_gains(), (0.0, 1.0)); // full right
        s.balance_bits.store(0.0f32.to_bits(), RELAXED);
        assert_eq!(s.channel_gains(), (1.0, 1.0)); // centered
    }
}
