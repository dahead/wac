//! Visualizer support: a PCM tap fed by the output callback, and an FFT
//! spectrum analyzer.
//!
//! The output callback pushes the mono mix of what it emits into a [`VizRing`];
//! the UI reads the most recent samples for the oscilloscope and runs them
//! through [`Analyzer`] for the spectrum.

use std::f32::consts::PI;
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};

use rustfft::num_complex::Complex;
use rustfft::{Fft, FftPlanner};

/// Capacity (mono samples) of the visualizer tap ring.
pub(crate) const VIZ_RING: usize = 4096;

/// A fixed-size stereo ring of recently-output samples, **lock-free** so the
/// realtime output callback (sole producer) can write it without ever blocking
/// — or being blocked by — the UI thread (sole consumer) reading it at the
/// frame rate. A Mutex here caused either audio dropouts (callback blocks on
/// the UI) or a dead tap (callback skips via `try_lock`); a lock-free ring
/// avoids both. Cells are `f32` bits in `AtomicU32` (Relaxed) — a torn read
/// during a wrap is visually irrelevant for a visualizer.
///
/// Keeps left and right separately so the visualizer can present a true stereo
/// waveform/spectrum (the AVS `visData` shape) while still offering a mono mix
/// for wac's own embedded visualizer.
pub(crate) struct VizRing {
    bufl: Box<[AtomicU32]>,
    bufr: Box<[AtomicU32]>,
    /// Next write index. Only the producer advances it.
    pos: AtomicUsize,
}

impl VizRing {
    pub fn new() -> Self {
        let mk = || {
            (0..VIZ_RING)
                .map(|_| AtomicU32::new(0))
                .collect::<Box<[_]>>()
        };
        Self {
            bufl: mk(),
            bufr: mk(),
            pos: AtomicUsize::new(0),
        }
    }

    /// Push one stereo frame (mono sources pass the same value for both). Takes
    /// `&self`: the realtime producer writes lock-free.
    pub fn push(&self, l: f32, r: f32) {
        let p = self.pos.load(Ordering::Relaxed);
        self.bufl[p].store(l.to_bits(), Ordering::Relaxed);
        self.bufr[p].store(r.to_bits(), Ordering::Relaxed);
        self.pos.store((p + 1) % VIZ_RING, Ordering::Relaxed);
    }

    #[inline]
    fn read_at(buf: &[AtomicU32], idx: usize) -> f32 {
        f32::from_bits(buf[idx].load(Ordering::Relaxed))
    }

    /// Copy the most recent `n` samples as a mono mix (chronological order).
    pub fn latest(&self, n: usize, out: &mut Vec<f32>) {
        out.clear();
        let n = n.min(VIZ_RING);
        let pos = self.pos.load(Ordering::Relaxed);
        for i in 0..n {
            let idx = (pos + VIZ_RING - n + i) % VIZ_RING;
            out.push((Self::read_at(&self.bufl, idx) + Self::read_at(&self.bufr, idx)) * 0.5);
        }
    }

    /// Copy the most recent `n` samples per channel (chronological order).
    pub fn latest_stereo(&self, n: usize, left: &mut Vec<f32>, right: &mut Vec<f32>) {
        left.clear();
        right.clear();
        let n = n.min(VIZ_RING);
        let pos = self.pos.load(Ordering::Relaxed);
        for i in 0..n {
            let idx = (pos + VIZ_RING - n + i) % VIZ_RING;
            left.push(Self::read_at(&self.bufl, idx));
            right.push(Self::read_at(&self.bufr, idx));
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

// ---------------------------------------------------------------------------
// VisAnalyzer: builds Winamp's `visData` shape for visualization plugins (AVS).
// ---------------------------------------------------------------------------

const VIS_FFT_N: usize = 1024;

/// Produces a [`vis_api::VisData`] (spectrum + waveform, two channels, 576
/// points each, bytes `0..=255`) from recent stereo PCM — the exact layout a
/// Winamp visualization plugin consumes.
pub struct VisAnalyzer {
    fft: Arc<dyn Fft<f32>>,
    window: Vec<f32>,
    buf: Vec<Complex<f32>>,
}

impl std::fmt::Debug for VisAnalyzer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VisAnalyzer").finish_non_exhaustive()
    }
}

impl Default for VisAnalyzer {
    fn default() -> Self {
        Self::new()
    }
}

impl VisAnalyzer {
    pub fn new() -> Self {
        let fft = FftPlanner::new().plan_fft_forward(VIS_FFT_N);
        let window = (0..VIS_FFT_N)
            .map(|i| 0.5 - 0.5 * (2.0 * PI * i as f32 / (VIS_FFT_N as f32 - 1.0)).cos())
            .collect();
        Self {
            fft,
            window,
            buf: vec![Complex::new(0.0, 0.0); VIS_FFT_N],
        }
    }

    /// Fill one channel's waveform (`576` bytes, `128` = zero) from `samples`.
    fn waveform_into(samples: &[f32], out: &mut [u8; vis_api::VIS_POINTS]) {
        let n = vis_api::VIS_POINTS;
        let start = samples.len().saturating_sub(n);
        for (o, s) in out
            .iter_mut()
            .zip(samples[start..].iter().chain(std::iter::repeat(&0.0)))
        {
            *o = (128.0 + (s.clamp(-1.0, 1.0) * 127.0)).round() as u8;
        }
    }

    /// Fill one channel's spectrum (`576` magnitude bytes) from `samples`.
    fn spectrum_into(&mut self, samples: &[f32], out: &mut [u8; vis_api::VIS_POINTS]) {
        let start = samples.len().saturating_sub(VIS_FFT_N);
        for i in 0..VIS_FFT_N {
            let s = samples.get(start + i).copied().unwrap_or(0.0);
            self.buf[i] = Complex::new(s * self.window[i], 0.0);
        }
        self.fft.process(&mut self.buf);
        let half = VIS_FFT_N / 2;
        let points = vis_api::VIS_POINTS;
        for (b, o) in out.iter_mut().enumerate() {
            // Stretch `half` usable FFT bins across the 576 output points.
            let bin = (b * half / points).clamp(1, half - 1);
            let mag = self.buf[bin].norm();
            // Log-scale to 0..255 (matches the perceptual range AVS expects).
            let db = (mag + 1e-6).log10();
            let v = ((db + 2.5) / 4.0).clamp(0.0, 1.0);
            *o = (v * 255.0) as u8;
        }
    }

    /// Build a full [`vis_api::VisData`] from recent left/right PCM.
    pub fn build(
        &mut self,
        left: &[f32],
        right: &[f32],
        sample_rate: u32,
        channels: u8,
    ) -> vis_api::VisData {
        let mut d = vis_api::VisData {
            sample_rate,
            channels,
            ..Default::default()
        };
        Self::waveform_into(left, &mut d.waveform[0]);
        Self::waveform_into(right, &mut d.waveform[1]);
        self.spectrum_into(left, &mut d.spectrum[0]);
        self.spectrum_into(right, &mut d.spectrum[1]);
        d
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
