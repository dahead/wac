//! Stereo / spatial plugins. These need a stereo (2-channel) stream; on any
//! other channel count they pass the signal through unchanged.

use crate::{DspPlugin, Param};

/// Mid-side stereo widener: scales the side (L−R) component by `width`.
#[derive(Debug, Clone, Copy)]
pub struct StereoWidener {
    width: f32,
}

impl StereoWidener {
    pub fn new(width: f32) -> Self {
        Self { width }
    }
}

impl Default for StereoWidener {
    fn default() -> Self {
        Self::new(1.6)
    }
}

impl DspPlugin for StereoWidener {
    fn name(&self) -> &str {
        "Stereo Widener"
    }

    fn process(&mut self, samples: &mut [f32], _sample_rate: u32, channels: usize) {
        if channels != 2 {
            return;
        }
        for frame in samples.chunks_exact_mut(2) {
            let (l, r) = (frame[0], frame[1]);
            let mid = (l + r) * 0.5;
            let side = (l - r) * 0.5 * self.width;
            frame[0] = mid + side;
            frame[1] = mid - side;
        }
    }

    fn params(&self) -> Vec<Param> {
        vec![Param::new("Width", self.width, 0.0, 2.0, 0.1, "")]
    }

    fn set_param(&mut self, index: usize, value: f32) {
        if index == 0 {
            self.width = value.clamp(0.0, 2.0);
        }
    }
}

/// Vocal remover (karaoke): cancels the center-panned content (L−R sides remain).
#[derive(Debug, Default, Clone, Copy)]
pub struct VocalRemover;

impl VocalRemover {
    pub fn new() -> Self {
        Self
    }
}

impl DspPlugin for VocalRemover {
    fn name(&self) -> &str {
        "Vocal Remover"
    }

    fn process(&mut self, samples: &mut [f32], _sample_rate: u32, channels: usize) {
        if channels != 2 {
            return;
        }
        for frame in samples.chunks_exact_mut(2) {
            let side = (frame[0] - frame[1]) * 0.5;
            frame[0] = side;
            frame[1] = -side;
        }
    }
}

/// Mono downmix: both channels become the average of the two.
#[derive(Debug, Default, Clone, Copy)]
pub struct Mono;

impl Mono {
    pub fn new() -> Self {
        Self
    }
}

impl DspPlugin for Mono {
    fn name(&self) -> &str {
        "Mono"
    }

    fn process(&mut self, samples: &mut [f32], _sample_rate: u32, channels: usize) {
        if channels != 2 {
            return;
        }
        for frame in samples.chunks_exact_mut(2) {
            let avg = (frame[0] + frame[1]) * 0.5;
            frame[0] = avg;
            frame[1] = avg;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn widener_increases_the_side() {
        let mut w = StereoWidener::new(1.6);
        let mut buf = [1.0f32, 0.0]; // hard-left
        w.process(&mut buf, 44_100, 2);
        assert!((buf[0] - buf[1]).abs() > 1.0, "side not widened");
    }

    #[test]
    fn vocal_remover_cancels_center() {
        let mut v = VocalRemover::new();
        let mut center = [0.7f32, 0.7]; // identical L/R = centered
        v.process(&mut center, 44_100, 2);
        assert!(center[0].abs() < 1e-6 && center[1].abs() < 1e-6);
        // Panned content survives.
        let mut panned = [1.0f32, 0.0];
        v.process(&mut panned, 44_100, 2);
        assert!(panned[0].abs() > 0.4);
    }

    #[test]
    fn mono_equalizes_channels_and_passes_through_non_stereo() {
        let mut m = Mono::new();
        let mut buf = [1.0f32, 0.0];
        m.process(&mut buf, 44_100, 2);
        assert_eq!(buf, [0.5, 0.5]);
        // Non-stereo is untouched.
        let mut three = [1.0f32, 2.0, 3.0];
        m.process(&mut three, 44_100, 3);
        assert_eq!(three, [1.0, 2.0, 3.0]);
    }
}
