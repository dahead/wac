//! DSP plugin host (phase: Pipeline).
//!
//! Defines the [`DspPlugin`] trait, will host a `libloading` loader for `.so`
//! files in `~/.config/wac/plugins/`, and ships built-in reference plugins.
//! Plugins are inserted into the audio chain **post-EQ**.

/// A processing stage in the audio chain.
///
/// Implementors mutate interleaved `f32` samples in place. `process` runs on the
/// real-time audio thread, so implementations must not allocate, lock, or block.
pub trait DspPlugin: Send {
    /// Human-readable name shown in the plugin list UI.
    fn name(&self) -> &str;

    /// Process one buffer of interleaved samples in place at the given sample rate (Hz).
    fn process(&mut self, samples: &mut [f32], sample_rate: u32);
}
