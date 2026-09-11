//! 10-band peaking equalizer (RBJ biquads) plus a preamp.
//!
//! Sits in the audio chain after resampling and before the output buffer:
//! `decode → resample → EQ → buffer`. Each band is a peaking filter at a fixed
//! Winamp frequency; filters cascade per channel in Direct Form II transposed.
//! Coefficients are recomputed only when gains change (not per sample).
//!
//! The band centres are Winamp's and are not evenly spaced: 60→170 Hz is 1.50
//! octaves, but 12k→14k is 0.22 and 14k→16k is 0.19, against filters one octave
//! wide. Driving each filter with its own slider therefore does not deliver
//! what the slider says — the top three add up to +26.5 dB where the UI asks
//! for +12, and ten sliders at +12 give a lumpy +13.6…+27.7 dB rather than a
//! flat lift. So [`Eq::set_gains`] treats the sliders as the *wanted response*
//! and solves for the band gains that produce it. See `eq_response.rs`.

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

/// Reference gain the interaction matrix is measured at. A band's normalized
/// influence on its neighbours drifts by at most 0.03 between +3 and +12 dB
/// (`eq_shape_linearity`), so one matrix covers the whole slider range and the
/// refinement passes below absorb the remainder.
const REF_GAIN_DB: f32 = 12.0;

/// Refinement passes over the exact response after the linear solve. Two
/// already leave every reachable curve within 0.1 dB; the third is margin.
const REFINE: usize = 3;

/// Ridge term on the solve. Some curves cannot be built from these filters at
/// all — a ±12 dB zigzag across 12k/14k/16k asks for a sign change every fifth
/// of an octave from filters an octave wide — and a plain inverse answers those
/// with gains in the hundreds of dB. This penalizes the gain vector's size, so
/// the solve stays exact where the curve is reachable and degrades to the
/// closest reachable curve where it is not, instead of exploding.
const LAMBDA: f32 = 1e-3;

/// Ceiling on a solved band gain. Measured against every slider setting in
/// `eq_solver_limits`: the most any single slider needs is 25.8 dB (14 kHz at
/// +12 dB, 48 kHz output), so 30 dB reaches every curve a slider can ask for
/// one at a time, and caps how far an unreachable one can drive the filters.
const MAX_BAND_DB: f32 = 30.0;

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

    /// Magnitude response at `f` in dB, evaluated from the coefficients.
    /// `f64` throughout: the denominator nearly cancels at a deep cut.
    fn response_db(&self, fs: f32, f: f32) -> f32 {
        let w = 2.0 * std::f64::consts::PI * f as f64 / fs as f64;
        let (s1, c1) = w.sin_cos();
        let (s2, c2) = (2.0 * w).sin_cos();
        let (b0, b1a1, b2, a2) = (
            self.b0 as f64,
            self.b1a1 as f64,
            self.b2 as f64,
            self.a2 as f64,
        );
        let num = (b0 + b1a1 * c1 + b2 * c2).hypot(b1a1 * s1 + b2 * s2);
        let den = (1.0 + b1a1 * c1 + a2 * c2).hypot(b1a1 * s1 + a2 * s2);
        (20.0 * (num / den).log10()) as f32
    }
}

/// `m[i][b]`: dB delivered at centre `i` per dB asked of band `b`. The identity
/// would mean ten independent sliders; the real thing is far from it. A band
/// above Nyquist gets a zero row and column (and a 1 on the diagonal, to keep
/// the solve non-singular) so it drops out of both the gains and the targets.
fn interaction_matrix(fs: f32) -> ([[f32; BANDS]; BANDS], [bool; BANDS]) {
    let mut m = [[0.0f32; BANDS]; BANDS];
    let mut active = [false; BANDS];
    for b in 0..BANDS {
        active[b] = FREQS[b] < fs * 0.49;
        if !active[b] {
            m[b][b] = 1.0;
            continue;
        }
        let filter = Biquad::peaking(fs, FREQS[b], Q, REF_GAIN_DB);
        for i in 0..BANDS {
            m[i][b] = filter.response_db(fs, FREQS[i]) / REF_GAIN_DB;
        }
    }
    for b in 0..BANDS {
        if !active[b] {
            m[b] = [0.0; BANDS]; // no constraint at a frequency the filters cannot reach
            m[b][b] = 1.0;
        }
    }
    (m, active)
}

/// `mᵀ · m + lambda · I`, the normal equations of the least-squares fit.
fn normal_equations(m: &[[f32; BANDS]; BANDS]) -> [[f32; BANDS]; BANDS] {
    let mut n = [[0.0f32; BANDS]; BANDS];
    for (r, row) in n.iter_mut().enumerate() {
        for (c, cell) in row.iter_mut().enumerate() {
            *cell = (0..BANDS).map(|k| m[k][r] * m[k][c]).sum::<f32>();
            if r == c {
                *cell += LAMBDA;
            }
        }
    }
    n
}

/// `mᵀ · v`.
fn transpose_mul(m: &[[f32; BANDS]; BANDS], v: &[f32; BANDS]) -> [f32; BANDS] {
    std::array::from_fn(|c| (0..BANDS).map(|k| m[k][c] * v[k]).sum())
}

/// Solve `m · x = rhs` by Gaussian elimination with partial pivoting. Ten
/// unknowns, run only when the sliders move.
fn solve(m: &[[f32; BANDS]; BANDS], rhs: &[f32; BANDS]) -> [f32; BANDS] {
    let mut a = *m;
    let mut x = *rhs;
    for col in 0..BANDS {
        let pivot = (col..BANDS).max_by(|&r, &s| {
            a[r][col]
                .abs()
                .partial_cmp(&a[s][col].abs())
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        let Some(p) = pivot else { continue };
        a.swap(col, p);
        x.swap(col, p);
        if a[col][col].abs() < 1e-9 {
            continue; // degenerate column: leave this unknown at zero
        }
        for row in col + 1..BANDS {
            let factor = a[row][col] / a[col][col];
            if factor == 0.0 {
                continue;
            }
            let (done, rest) = a.split_at_mut(row);
            for (cell, pivot) in rest[0][col..].iter_mut().zip(&done[col][col..]) {
                *cell -= factor * pivot;
            }
            x[row] -= factor * x[col];
        }
    }
    let mut out = [0.0f32; BANDS];
    for row in (0..BANDS).rev() {
        if a[row][row].abs() < 1e-9 {
            continue;
        }
        let mut sum = x[row];
        for (coeff, solved) in a[row][row + 1..].iter().zip(&out[row + 1..]) {
            sum -= coeff * solved;
        }
        out[row] = sum / a[row][row];
    }
    out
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
    /// How much each band leaks into every other band's centre, fixed for this
    /// sample rate. `set_gains` inverts it.
    interaction: [[f32; BANDS]; BANDS],
    /// `interactionᵀ · interaction + LAMBDA · I`, precomputed because every
    /// slider move solves against it.
    normal: [[f32; BANDS]; BANDS],
    /// False for a band whose centre is above Nyquist at this sample rate.
    active: [bool; BANDS],
}

impl Eq {
    /// Create a flat (0 dB), disabled EQ for the given output format.
    pub fn new(sample_rate: u32, channels: usize) -> Self {
        let channels = channels.max(1);
        let fs = sample_rate as f32;
        let (interaction, active) = interaction_matrix(fs);
        let normal = normal_equations(&interaction);
        let mut eq = Self {
            sample_rate: fs,
            channels,
            enabled: false,
            preamp: 1.0,
            bands: [Biquad::unity(); BANDS],
            states: vec![[State::default(); BANDS]; channels],
            interaction,
            normal,
            active,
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

    /// What the cascade delivers at each band centre for these band gains.
    fn delivered_db(&self, band_gains: &[f32; BANDS]) -> [f32; BANDS] {
        let mut out = [0.0f32; BANDS];
        for (b, gain) in band_gains.iter().enumerate() {
            let filter = Biquad::peaking(self.sample_rate, FREQS[b], Q, *gain);
            for (i, o) in out.iter_mut().enumerate() {
                *o += filter.response_db(self.sample_rate, FREQS[i]);
            }
        }
        out
    }

    /// Band gains whose combined response hits `wanted` at the band centres:
    /// one linear solve against the interaction matrix, then refinement passes
    /// against the exact response to absorb the matrix's slight gain drift.
    fn solve_gains(&self, wanted: &[f32; BANDS]) -> [f32; BANDS] {
        let mut target = *wanted;
        for (t, active) in target.iter_mut().zip(self.active) {
            if !active {
                *t = 0.0;
            }
        }
        let mut gains = solve(&self.normal, &transpose_mul(&self.interaction, &target));
        for _ in 0..REFINE {
            let delivered = self.delivered_db(&gains);
            let mut err = [0.0f32; BANDS];
            for i in 0..BANDS {
                // A centre above Nyquist has no filter and so no error to
                // correct; leaving it in would hand the dead band a gain.
                err[i] = if self.active[i] {
                    target[i] - delivered[i]
                } else {
                    0.0
                };
            }
            let step = solve(&self.normal, &transpose_mul(&self.interaction, &err));
            for ((g, d), active) in gains.iter_mut().zip(step).zip(self.active) {
                *g = if active {
                    (*g + d).clamp(-MAX_BAND_DB, MAX_BAND_DB)
                } else {
                    0.0
                };
            }
        }
        gains
    }

    /// Set the response the sliders ask for (dB per band) and recompute
    /// coefficients. The values are a *wanted response at the band centres*,
    /// not per-filter gains: see [`Eq::solve_gains`].
    pub fn set_gains(&mut self, gains_db: &[f32; BANDS]) {
        let solved = self.solve_gains(gains_db);
        for i in 0..BANDS {
            self.bands[i] = Biquad::peaking(self.sample_rate, FREQS[i], Q, solved[i]);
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
