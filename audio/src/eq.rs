//! 10-band peaking equalizer (RBJ biquads) plus a preamp.
//!
//! Sits in the audio chain after resampling and before the output buffer:
//! `decode → resample → EQ → buffer`. Each band is a peaking filter at a fixed
//! Winamp frequency; filters cascade per channel in Direct Form II transposed.
//! Coefficients are recomputed only when gains change (not per sample).

use std::f32::consts::PI;

/// Number of EQ bands.
pub const BANDS: usize = 10;

/// Winamp's 10 band center frequencies (Hz).
pub const FREQS: [f32; BANDS] = [
    60.0, 170.0, 310.0, 600.0, 1000.0, 3000.0, 6000.0, 12000.0, 14000.0, 16000.0,
];

/// Per-band gain range (± dB) the UI maps onto.
pub const GAIN_DB_RANGE: f32 = 12.0;

/// Filter Q for the peaking bands (roughly one-octave-ish).
const Q: f32 = 1.41;

#[derive(Clone, Copy)]
struct Biquad {
    b0: f32,
    /// Shared `b1`/`a1` coefficient: for an RBJ peaking EQ both equal
    /// `-2·cos(ω0)/a0`, so one field (and one multiply per sample) suffices.
    b1a1: f32,
    b2: f32,
    a2: f32,
}

impl Biquad {
    /// A pass-through filter.
    fn unity() -> Self {
        Self {
            b0: 1.0,
            b1a1: 0.0,
            b2: 0.0,
            a2: 0.0,
        }
    }

    /// RBJ cookbook peaking-EQ coefficients (normalized so `a0 == 1`).
    fn peaking(fs: f32, f0: f32, q: f32, gain_db: f32) -> Self {
        if f0 >= fs * 0.49 {
            return Self::unity(); // band above Nyquist — leave the signal alone
        }
        let a = 10f32.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * f0 / fs;
        let (sw, cw) = w0.sin_cos();
        let alpha = sw / (2.0 * q);
        let a0 = 1.0 + alpha / a;
        Self {
            b0: (1.0 + alpha * a) / a0,
            b1a1: (-2.0 * cw) / a0,
            b2: (1.0 - alpha * a) / a0,
            a2: (1.0 - alpha / a) / a0,
        }
    }

    #[inline]
    fn process(&self, st: &mut State, x: f32) -> f32 {
        let y = self.b0 * x + st.z1;
        st.z1 = self.b1a1 * (x - y) + st.z2;
        st.z2 = self.b2 * x - self.a2 * y;
        y
    }
}

#[derive(Clone, Copy, Default)]
struct State {
    z1: f32,
    z2: f32,
}

/// A 10-band EQ with preamp, processing interleaved samples in place.
pub struct Eq {
    sample_rate: f32,
    channels: usize,
    enabled: bool,
    /// Preamp as a linear gain.
    preamp: f32,
    bands: [Biquad; BANDS],
    /// Per-channel filter memory: `states[channel][band]`.
    states: Vec<[State; BANDS]>,
}

impl Eq {
    /// Create a flat (0 dB), disabled EQ for the given output format.
    pub fn new(sample_rate: u32, channels: usize) -> Self {
        let channels = channels.max(1);
        let mut eq = Self {
            sample_rate: sample_rate as f32,
            channels,
            enabled: false,
            preamp: 1.0,
            bands: [Biquad::unity(); BANDS],
            states: vec![[State::default(); BANDS]; channels],
        };
        eq.set_gains(&[0.0; BANDS]);
        eq
    }

    /// Enable/disable the EQ. Toggling resets filter memory to avoid a transient.
    pub fn set_enabled(&mut self, on: bool) {
        if on != self.enabled {
            self.enabled = on;
            for s in &mut self.states {
                *s = [State::default(); BANDS];
            }
        }
    }

    /// Set the preamp gain in dB.
    pub fn set_preamp_db(&mut self, db: f32) {
        self.preamp = 10f32.powf(db / 20.0);
    }

    /// Set all band gains (dB) and recompute coefficients.
    pub fn set_gains(&mut self, gains_db: &[f32; BANDS]) {
        for i in 0..BANDS {
            self.bands[i] = Biquad::peaking(self.sample_rate, FREQS[i], Q, gains_db[i]);
        }
    }

    /// Process interleaved samples in place (no-op when disabled).
    pub fn process(&mut self, samples: &mut [f32]) {
        if !self.enabled {
            return;
        }
        // Frame-wise iteration: no per-sample `%` and no double indexing
        // (`states[c][b]`) in the inner loop — this runs 10 biquads per sample.
        for frame in samples.chunks_exact_mut(self.channels) {
            for (s, states) in frame.iter_mut().zip(self.states.iter_mut()) {
                let mut x = *s * self.preamp;
                for (band, st) in self.bands.iter().zip(states.iter_mut()) {
                    x = band.process(st, x);
                }
                *s = x;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{BANDS, Eq, FREQS};

    fn rms(samples: &[f32]) -> f32 {
        (samples.iter().map(|s| s * s).sum::<f32>() / samples.len() as f32).sqrt()
    }

    fn sine(freq: f32, fs: f32, n: usize) -> Vec<f32> {
        (0..n)
            .map(|i| (2.0 * std::f32::consts::PI * freq * i as f32 / fs).sin())
            .collect()
    }

    #[test]
    fn flat_eq_is_near_unity() {
        let mut eq = Eq::new(44_100, 1);
        eq.set_enabled(true);
        let input = sine(1000.0, 44_100.0, 8192);
        let mut buf = input.clone();
        eq.process(&mut buf);
        // Skip the settling transient.
        let (a, b) = (&input[1000..], &buf[1000..]);
        assert!((rms(a) - rms(b)).abs() < 0.02, "flat EQ changed level");
    }

    #[test]
    fn boosting_a_band_raises_that_frequency() {
        let band = 4; // 1000 Hz
        let mut gains = [0.0f32; BANDS];
        gains[band] = 12.0;
        let mut eq = Eq::new(44_100, 1);
        eq.set_enabled(true);
        eq.set_gains(&gains);

        let input = sine(FREQS[band], 44_100.0, 8192);
        let mut buf = input.clone();
        eq.process(&mut buf);
        assert!(
            rms(&buf[2000..]) > rms(&input[2000..]) * 1.5,
            "expected ~+12dB boost at band frequency"
        );
    }

    #[test]
    fn disabled_eq_is_passthrough() {
        let mut eq = Eq::new(44_100, 1);
        eq.set_gains(&[12.0; BANDS]); // gains set, but EQ left disabled
        let mut buf = sine(1000.0, 44_100.0, 256);
        let copy = buf.clone();
        eq.process(&mut buf);
        assert_eq!(buf, copy);
    }
}

#[cfg(test)]
#[path = "eq_response.rs"]
mod response;
