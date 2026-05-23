//! A small RBJ-cookbook biquad filter with per-channel state, for the tone
//! plugins (shelves and low/high-pass). Coefficients are normalized by `a0`.

use std::f32::consts::PI;

/// Maximum channels we keep filter state for (MP3 is mono/stereo).
const MAX_CH: usize = 8;

/// A normalized biquad: `y = b0·x + b1·x₋₁ + b2·x₋₂ − a1·y₋₁ − a2·y₋₂`.
#[derive(Debug, Clone)]
pub struct Biquad {
    b0: f32,
    b1: f32,
    b2: f32,
    a1: f32,
    a2: f32,
    x1: [f32; MAX_CH],
    x2: [f32; MAX_CH],
    y1: [f32; MAX_CH],
    y2: [f32; MAX_CH],
}

impl Biquad {
    fn from_raw(b0: f32, b1: f32, b2: f32, a0: f32, a1: f32, a2: f32) -> Self {
        Self {
            b0: b0 / a0,
            b1: b1 / a0,
            b2: b2 / a0,
            a1: a1 / a0,
            a2: a2 / a0,
            x1: [0.0; MAX_CH],
            x2: [0.0; MAX_CH],
            y1: [0.0; MAX_CH],
            y2: [0.0; MAX_CH],
        }
    }

    /// Low-shelf boosting/cutting below `f0` by `gain_db` (shelf slope S = 1).
    pub fn low_shelf(fs: u32, f0: f32, gain_db: f32) -> Self {
        let a = 10f32.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * f0 / fs as f32;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / 2.0 * 2.0_f32.sqrt();
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        Self::from_raw(
            a * ((a + 1.0) - (a - 1.0) * cos + two_sqrt_a_alpha),
            2.0 * a * ((a - 1.0) - (a + 1.0) * cos),
            a * ((a + 1.0) - (a - 1.0) * cos - two_sqrt_a_alpha),
            (a + 1.0) + (a - 1.0) * cos + two_sqrt_a_alpha,
            -2.0 * ((a - 1.0) + (a + 1.0) * cos),
            (a + 1.0) + (a - 1.0) * cos - two_sqrt_a_alpha,
        )
    }

    /// High-shelf boosting/cutting above `f0` by `gain_db` (shelf slope S = 1).
    pub fn high_shelf(fs: u32, f0: f32, gain_db: f32) -> Self {
        let a = 10f32.powf(gain_db / 40.0);
        let w0 = 2.0 * PI * f0 / fs as f32;
        let (sin, cos) = w0.sin_cos();
        let alpha = sin / 2.0 * 2.0_f32.sqrt();
        let two_sqrt_a_alpha = 2.0 * a.sqrt() * alpha;
        Self::from_raw(
            a * ((a + 1.0) + (a - 1.0) * cos + two_sqrt_a_alpha),
            -2.0 * a * ((a - 1.0) + (a + 1.0) * cos),
            a * ((a + 1.0) + (a - 1.0) * cos - two_sqrt_a_alpha),
            (a + 1.0) - (a - 1.0) * cos + two_sqrt_a_alpha,
            2.0 * ((a - 1.0) - (a + 1.0) * cos),
            (a + 1.0) - (a - 1.0) * cos - two_sqrt_a_alpha,
        )
    }

    /// Filter one sample on channel `ch`.
    fn tick(&mut self, x: f32, ch: usize) -> f32 {
        let y = self.b0 * x + self.b1 * self.x1[ch] + self.b2 * self.x2[ch]
            - self.a1 * self.y1[ch]
            - self.a2 * self.y2[ch];
        self.x2[ch] = self.x1[ch];
        self.x1[ch] = x;
        self.y2[ch] = self.y1[ch];
        self.y1[ch] = y;
        y
    }

    /// Filter an interleaved buffer in place.
    pub fn process(&mut self, samples: &mut [f32], channels: usize) {
        let ch_count = channels.max(1);
        for (i, s) in samples.iter_mut().enumerate() {
            let ch = (i % ch_count).min(MAX_CH - 1);
            *s = self.tick(*s, ch);
        }
    }
}
