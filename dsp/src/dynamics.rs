//! Dynamics plugins: limiter, compressor, noise gate.
//!
//! Each tracks a channel-linked gain envelope (one gain for the whole frame,
//! driven by the loudest channel) and smooths it with attack/release coefficients.

use crate::{DspPlugin, Param};

/// Smoothing coefficient for a one-pole follower with time constant `secs`.
fn coeff(secs: f32, fs: f32) -> f32 {
    if secs <= 0.0 {
        1.0
    } else {
        1.0 - (-1.0 / (secs * fs)).exp()
    }
}

/// Peak magnitude across the `channels` samples of the frame at `base`.
fn frame_peak(samples: &[f32], base: usize, channels: usize) -> f32 {
    (0..channels).fold(0.0f32, |m, c| m.max(samples[base + c].abs()))
}

/// A brick-wall-ish peak limiter: holds the output below `ceiling`.
#[derive(Debug)]
pub struct Limiter {
    ceiling: f32,
    gain: f32,
    attack: f32,
    release: f32,
}

impl Limiter {
    pub fn new() -> Self {
        Self {
            ceiling: 0.95,
            gain: 1.0,
            attack: 0.001,
            release: 0.1,
        }
    }
}

impl Default for Limiter {
    fn default() -> Self {
        Self::new()
    }
}

impl DspPlugin for Limiter {
    fn name(&self) -> &str {
        "Limiter"
    }

    fn process(&mut self, samples: &mut [f32], sample_rate: u32, channels: usize) {
        let ch = channels.max(1);
        let fs = sample_rate as f32;
        let (atk, rel) = (coeff(self.attack, fs), coeff(self.release, fs));
        for base in (0..samples.len().saturating_sub(ch - 1)).step_by(ch) {
            let peak = frame_peak(samples, base, ch);
            let target = if peak > self.ceiling {
                self.ceiling / peak
            } else {
                1.0
            };
            let c = if target < self.gain { atk } else { rel };
            self.gain += (target - self.gain) * c;
            for s in &mut samples[base..base + ch] {
                *s *= self.gain;
            }
        }
    }

    fn params(&self) -> Vec<Param> {
        vec![Param::new("Ceiling", self.ceiling, 0.1, 1.0, 0.05, "")]
    }

    fn set_param(&mut self, index: usize, value: f32) {
        if index == 0 {
            self.ceiling = value.clamp(0.1, 1.0);
        }
    }
}

/// A downward compressor (fixed threshold/ratio, no makeup gain).
#[derive(Debug)]
pub struct Compressor {
    threshold_db: f32,
    ratio: f32,
    gain: f32,
    attack: f32,
    release: f32,
}

impl Compressor {
    pub fn new() -> Self {
        Self {
            threshold_db: -18.0,
            ratio: 4.0,
            gain: 1.0,
            attack: 0.005,
            release: 0.1,
        }
    }
}

impl Default for Compressor {
    fn default() -> Self {
        Self::new()
    }
}

impl DspPlugin for Compressor {
    fn name(&self) -> &str {
        "Compressor"
    }

    fn process(&mut self, samples: &mut [f32], sample_rate: u32, channels: usize) {
        let ch = channels.max(1);
        let fs = sample_rate as f32;
        let (atk, rel) = (coeff(self.attack, fs), coeff(self.release, fs));
        for base in (0..samples.len().saturating_sub(ch - 1)).step_by(ch) {
            let peak = frame_peak(samples, base, ch).max(1e-6);
            let level_db = 20.0 * peak.log10();
            let over = level_db - self.threshold_db;
            let target_db = if over > 0.0 {
                -over * (1.0 - 1.0 / self.ratio)
            } else {
                0.0
            };
            let target = 10f32.powf(target_db / 20.0);
            let c = if target < self.gain { atk } else { rel };
            self.gain += (target - self.gain) * c;
            for s in &mut samples[base..base + ch] {
                *s *= self.gain;
            }
        }
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::new("Threshold", self.threshold_db, -48.0, 0.0, 1.0, "dB"),
            Param::new("Ratio", self.ratio, 1.0, 20.0, 0.5, ":1"),
        ]
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            0 => self.threshold_db = value.clamp(-48.0, 0.0),
            1 => self.ratio = value.clamp(1.0, 20.0),
            _ => {}
        }
    }
}

/// A noise gate: attenuates the signal while it sits below `threshold`.
#[derive(Debug)]
pub struct NoiseGate {
    threshold: f32,
    gain: f32,
    attack: f32,
    release: f32,
}

impl NoiseGate {
    pub fn new() -> Self {
        Self {
            threshold: 0.01, // ≈ −40 dBFS
            gain: 0.0,
            attack: 0.001,
            release: 0.05,
        }
    }
}

impl Default for NoiseGate {
    fn default() -> Self {
        Self::new()
    }
}

impl DspPlugin for NoiseGate {
    fn name(&self) -> &str {
        "Noise Gate"
    }

    fn process(&mut self, samples: &mut [f32], sample_rate: u32, channels: usize) {
        let ch = channels.max(1);
        let fs = sample_rate as f32;
        let (atk, rel) = (coeff(self.attack, fs), coeff(self.release, fs));
        for base in (0..samples.len().saturating_sub(ch - 1)).step_by(ch) {
            let peak = frame_peak(samples, base, ch);
            let target = if peak >= self.threshold { 1.0 } else { 0.0 };
            // Open quickly (attack), close more slowly (release).
            let c = if target > self.gain { atk } else { rel };
            self.gain += (target - self.gain) * c;
            for s in &mut samples[base..base + ch] {
                *s *= self.gain;
            }
        }
    }

    fn params(&self) -> Vec<Param> {
        vec![Param::new(
            "Threshold",
            20.0 * self.threshold.max(1e-6).log10(),
            -60.0,
            -10.0,
            1.0,
            "dB",
        )]
    }

    fn set_param(&mut self, index: usize, value: f32) {
        if index == 0 {
            self.threshold = 10f32.powf(value.clamp(-60.0, -10.0) / 20.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn limiter_holds_below_ceiling() {
        let mut l = Limiter::new();
        let mut buf = vec![2.0f32; 8000]; // mono, well over the ceiling
        l.process(&mut buf, 44_100, 1);
        // After the attack settles, output sits at/below the ceiling.
        assert!(buf[7999].abs() <= 0.96, "got {}", buf[7999]);
    }

    #[test]
    fn compressor_reduces_loud_leaves_quiet() {
        let mut c = Compressor::new();
        let mut loud = vec![0.5f32; 8000]; // −6 dB, above −18 threshold
        c.process(&mut loud, 44_100, 1);
        assert!(
            buf_settled(&loud) < 0.4,
            "loud not compressed: {}",
            buf_settled(&loud)
        );

        let mut c2 = Compressor::new();
        let mut quiet = vec![0.05f32; 8000]; // −26 dB, below threshold
        c2.process(&mut quiet, 44_100, 1);
        assert!((buf_settled(&quiet) - 0.05).abs() < 0.005, "quiet changed");
    }

    #[test]
    fn gate_silences_below_threshold() {
        let mut g = NoiseGate::new();
        let mut low = vec![0.002f32; 8000]; // below 0.01
        g.process(&mut low, 44_100, 1);
        assert!(low[7999].abs() < 0.001, "gate didn't close: {}", low[7999]);

        let mut g2 = NoiseGate::new();
        let mut high = vec![0.5f32; 8000];
        g2.process(&mut high, 44_100, 1);
        assert!(high[7999].abs() > 0.4, "gate didn't open: {}", high[7999]);
    }

    fn buf_settled(buf: &[f32]) -> f32 {
        buf[buf.len() - 1].abs()
    }
}
