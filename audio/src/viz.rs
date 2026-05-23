//! Visualizer support: a PCM tap fed by the output callback, and an FFT
//! spectrum analyzer.
//!
//! The output callback pushes the mono mix of what it emits into a [`VizRing`];
//! the UI reads the most recent samples for the oscilloscope and runs them
//! through [`Analyzer`] for the spectrum.

use std::f32::consts::PI;
use std::sync::Arc;

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};

/// Capacity (mono samples) of the visualizer tap ring.
pub(crate) const VIZ_RING: usize = 4096;

/// A fixed-size mono ring buffer of recently-output samples.
pub(crate) struct VizRing {
    buf: Vec<f32>,
    pos: usize,
}

impl VizRing {
    pub fn new() -> Self {
        Self {
            buf: vec![0.0; VIZ_RING],
            pos: 0,
        }
    }

    pub fn push(&mut self, s: f32) {
        self.buf[self.pos] = s;
        self.pos = (self.pos + 1) % VIZ_RING;
    }

    /// Copy the most recent `n` samples (chronological order) into `out`.
    pub fn latest(&self, n: usize, out: &mut Vec<f32>) {
        out.clear();
        let n = n.min(VIZ_RING);
        for i in 0..n {
            let idx = (self.pos + VIZ_RING - n + i) % VIZ_RING;
            out.push(self.buf[idx]);
        }
    }
}

const FFT_N: usize = 512;

/// FFT spectrum analyzer producing log-spaced bar magnitudes in `[0, 1]`.
pub struct Analyzer {
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    buf: Vec<Complex<f32>>,
    out: Vec<f32>,
}

impl std::fmt::Debug for Analyzer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Analyzer").finish_non_exhaustive()
    }
}

impl Default for Analyzer {
    fn default() -> Self {
        Self::new()
    }
}

impl Analyzer {
    pub fn new() -> Self {
        let fft = FftPlanner::new().plan_fft_forward(FFT_N);
        let window = (0..FFT_N)
            .map(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / (FFT_N as f32 - 1.0)).cos())
            .collect();
        Self {
            fft,
            window,
            buf: vec![Complex::new(0.0, 0.0); FFT_N],
            out: Vec::new(),
        }
    }

    /// Compute `bars` spectrum magnitudes (0..1) from the tail of `samples`,
    /// grouped over log-spaced frequency bins.
    pub fn compute(&mut self, samples: &[f32], bars: usize) -> &[f32] {
        let start = samples.len().saturating_sub(FFT_N);
        for i in 0..FFT_N {
            let s = samples.get(start + i).copied().unwrap_or(0.0);
            self.buf[i] = Complex::new(s * self.window[i], 0.0);
        }
        self.fft.process(&mut self.buf);

        let half = FFT_N / 2;
        self.out.clear();
        self.out.resize(bars, 0.0);
        for b in 0..bars {
            let lo = log_bin(b, bars, half);
            let hi = log_bin(b + 1, bars, half).max(lo + 1).min(half);
            let mag = self.buf[lo..hi]
                .iter()
                .map(|c| c.norm())
                .fold(0.0f32, f32::max);
            // Log-scale magnitude to a 0..1 bar height.
            let db = (mag + 1e-6).log10();
            self.out[b] = ((db + 2.5) / 4.0).clamp(0.0, 1.0);
        }
        &self.out
    }
}

/// Map bar index `b` (of `bars`) to an FFT bin, log-spaced over `1..half`.
fn log_bin(b: usize, bars: usize, half: usize) -> usize {
    let frac = b as f32 / bars as f32;
    let (min, max) = (1.0f32, half as f32);
    (min * (max / min).powf(frac)) as usize
}

#[cfg(test)]
mod tests {
    use super::Analyzer;

    fn sine(freq: f32, fs: f32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| (2.0 * std::f32::consts::PI * freq * i as f32 / fs).sin())
            .collect()
    }

    #[test]
    fn silence_is_flat() {
        let mut a = Analyzer::new();
        let bars = a.compute(&vec![0.0; 1024], 20).to_vec();
        assert!(bars.iter().all(|&v| v < 0.05), "silence should be ~0");
    }

    #[test]
    fn tone_excites_a_bar() {
        let mut a = Analyzer::new();
        // A mid-frequency tone should light up some bar well above zero.
        let bars = a.compute(&sine(3000.0, 44_100.0, 4096), 20).to_vec();
        let peak = bars.iter().cloned().fold(0.0f32, f32::max);
        assert!(peak > 0.5, "expected a strong bar, got peak {peak}");
    }
}
