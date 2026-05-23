//! Built-in reference DSP plugins.

use crate::DspPlugin;

/// A constant-gain amplifier (defaults to a clearly-audible −6 dB).
#[derive(Debug, Clone, Copy)]
pub struct Gain {
    gain: f32,
}

impl Gain {
    /// Create a gain plugin with the given gain in dB.
    pub fn new(db: f32) -> Self {
        Self {
            gain: 10f32.powf(db / 20.0),
        }
    }
}

impl Default for Gain {
    fn default() -> Self {
        Self::new(-6.0)
    }
}

impl DspPlugin for Gain {
    fn name(&self) -> &str {
        "Gain (-6 dB)"
    }

    fn process(&mut self, samples: &mut [f32], _sample_rate: u32, _channels: usize) {
        for s in samples {
            *s *= self.gain;
        }
    }
}

/// A simple feedback-delay reverb.
///
/// Operates on the flat interleaved stream (the trait doesn't carry a channel
/// count), so there's slight inter-channel bleed — fine for a reference effect.
#[derive(Debug)]
pub struct Reverb {
    buf: Vec<f32>,
    pos: usize,
    feedback: f32,
    mix: f32,
}

impl Reverb {
    pub fn new() -> Self {
        Self {
            // ~40 ms of delay at 44.1 kHz stereo.
            buf: vec![0.0; 3500],
            pos: 0,
            feedback: 0.45,
            mix: 0.4,
        }
    }
}

impl Default for Reverb {
    fn default() -> Self {
        Self::new()
    }
}

impl DspPlugin for Reverb {
    fn name(&self) -> &str {
        "Reverb"
    }

    fn process(&mut self, samples: &mut [f32], _sample_rate: u32, _channels: usize) {
        let n = self.buf.len();
        for s in samples {
            let delayed = self.buf[self.pos];
            let out = *s + self.mix * delayed;
            self.buf[self.pos] = *s + delayed * self.feedback;
            self.pos = (self.pos + 1) % n;
            *s = out;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gain_scales_samples() {
        let mut g = Gain::new(-6.0);
        let mut buf = [1.0f32; 4];
        g.process(&mut buf, 44_100, 2);
        // -6 dB ≈ 0.501x.
        assert!(buf.iter().all(|&s| (s - 0.501).abs() < 0.01));
    }

    #[test]
    fn reverb_adds_a_tail() {
        let mut r = Reverb::new();
        // An impulse should produce later non-zero output (the delayed tail).
        let mut buf = vec![0.0f32; 8000];
        buf[0] = 1.0;
        r.process(&mut buf, 44_100, 2);
        assert!(
            buf[3500..].iter().any(|&s| s.abs() > 0.01),
            "expected a reverb tail"
        );
    }
}
