//! Modulation / time-based plugins: echo, chorus, flanger, phaser.

use std::f32::consts::{PI, TAU};

use crate::{DspPlugin, Param};

const MAX_CH: usize = 8;

/// An interleaved fractional delay line, lazily sized once channels are known.
#[derive(Debug, Default)]
struct Delay {
    buf: Vec<f32>,
    frames: usize,
    channels: usize,
    write: usize,
}

impl Delay {
    /// Ensure capacity for `max_frames` of delay across `channels` (one-time alloc).
    fn ensure(&mut self, max_frames: usize, channels: usize) {
        let frames = max_frames.max(1) + 2;
        let channels = channels.max(1);
        if self.frames != frames || self.channels != channels {
            self.buf = vec![0.0; frames * channels];
            self.frames = frames;
            self.channels = channels;
            self.write = 0;
        }
    }

    /// Sample written `back` frames ago on channel `ch` (`back` ≥ 1).
    fn read(&self, back: usize, ch: usize) -> f32 {
        let frame = (self.write + self.frames - (back % self.frames)) % self.frames;
        self.buf[frame * self.channels + ch]
    }

    /// Fractional tap `delay` frames back on channel `ch` (linear interpolation).
    fn tap(&self, delay: f32, ch: usize) -> f32 {
        let d = delay.clamp(1.0, (self.frames - 2) as f32);
        let i = d.floor() as usize;
        let frac = d - i as f32;
        let a = self.read(i, ch);
        let b = self.read(i + 1, ch);
        a + (b - a) * frac
    }

    fn write_sample(&mut self, ch: usize, v: f32) {
        self.buf[self.write * self.channels + ch] = v;
    }

    fn advance(&mut self) {
        self.write = (self.write + 1) % self.frames;
    }
}

/// A feedback echo (~300 ms).
#[derive(Debug, Default)]
pub struct Echo {
    delay: Delay,
    secs: f32,
    feedback: f32,
    mix: f32,
}

impl Echo {
    pub fn new() -> Self {
        Self {
            delay: Delay::default(),
            secs: 0.3,
            feedback: 0.4,
            mix: 0.5,
        }
    }
}

impl DspPlugin for Echo {
    fn name(&self) -> &str {
        "Echo"
    }

    fn process(&mut self, samples: &mut [f32], sample_rate: u32, channels: usize) {
        let ch_count = channels.max(1);
        let d = (self.secs * sample_rate as f32) as usize;
        self.delay.ensure(d, ch_count);
        for frame in samples.chunks_exact_mut(ch_count) {
            for (c, s) in frame.iter_mut().enumerate() {
                let ch = c.min(MAX_CH - 1);
                let delayed = self.delay.read(d, ch);
                let dry = *s;
                self.delay.write_sample(ch, dry + delayed * self.feedback);
                *s = dry + self.mix * delayed;
            }
            self.delay.advance();
        }
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::new("Time", self.secs * 1000.0, 50.0, 1000.0, 25.0, "ms"),
            Param::new("Feedback", self.feedback, 0.0, 0.9, 0.05, ""),
            Param::new("Mix", self.mix, 0.0, 1.0, 0.05, ""),
        ]
    }

    fn set_param(&mut self, index: usize, value: f32) {
        // The delay line resizes itself on the next `process` when `secs` changes.
        match index {
            0 => self.secs = (value / 1000.0).clamp(0.05, 1.0),
            1 => self.feedback = value.clamp(0.0, 0.9),
            2 => self.mix = value.clamp(0.0, 1.0),
            _ => {}
        }
    }
}

/// Shared LFO-modulated short delay used by chorus and flanger.
#[derive(Debug)]
struct ModDelay {
    name: &'static str,
    delay: Delay,
    phase: f32,
    rate_hz: f32,
    base_ms: f32,
    depth_ms: f32,
    feedback: f32,
    mix: f32,
}

impl DspPlugin for ModDelay {
    fn name(&self) -> &str {
        self.name
    }

    fn process(&mut self, samples: &mut [f32], sample_rate: u32, channels: usize) {
        let ch_count = channels.max(1);
        let fs = sample_rate as f32;
        let base = self.base_ms / 1000.0 * fs;
        let depth = self.depth_ms / 1000.0 * fs;
        self.delay.ensure((base + depth) as usize, ch_count);
        let inc = TAU * self.rate_hz / fs;
        for frame in samples.chunks_exact_mut(ch_count) {
            // The LFO only moves per frame — one `sin` here instead of one per
            // sample (each channel used to recompute the same value).
            let lfo = 0.5 + 0.5 * self.phase.sin();
            let d = base + depth * lfo;
            for (c, s) in frame.iter_mut().enumerate() {
                let ch = c.min(MAX_CH - 1);
                let wet = self.delay.tap(d, ch);
                let dry = *s;
                self.delay.write_sample(ch, dry + wet * self.feedback);
                *s = dry * (1.0 - self.mix) + wet * self.mix;
            }
            self.delay.advance();
            self.phase += inc;
            if self.phase >= TAU {
                self.phase -= TAU;
            }
        }
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::new("Rate", self.rate_hz, 0.05, 5.0, 0.05, "Hz"),
            Param::new("Depth", self.depth_ms, 0.5, 20.0, 0.5, "ms"),
            Param::new("Feedback", self.feedback, 0.0, 0.9, 0.05, ""),
            Param::new("Mix", self.mix, 0.0, 1.0, 0.05, ""),
        ]
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            0 => self.rate_hz = value.clamp(0.05, 5.0),
            1 => self.depth_ms = value.clamp(0.5, 20.0),
            2 => self.feedback = value.clamp(0.0, 0.9),
            3 => self.mix = value.clamp(0.0, 1.0),
            _ => {}
        }
    }
}

/// A chorus (thickening via a slow ~20 ms modulated delay, no feedback).
#[derive(Debug)]
pub struct Chorus;

impl Chorus {
    #[allow(clippy::new_ret_no_self)]
    pub fn new() -> impl DspPlugin {
        ModDelay {
            name: "Chorus",
            delay: Delay::default(),
            phase: 0.0,
            rate_hz: 0.8,
            base_ms: 20.0,
            depth_ms: 8.0,
            feedback: 0.0,
            mix: 0.5,
        }
    }
}

/// A flanger (sweeping ~2 ms modulated delay with feedback).
#[derive(Debug)]
pub struct Flanger;

impl Flanger {
    #[allow(clippy::new_ret_no_self)]
    pub fn new() -> impl DspPlugin {
        ModDelay {
            name: "Flanger",
            delay: Delay::default(),
            phase: 0.0,
            rate_hz: 0.3,
            base_ms: 1.0,
            depth_ms: 3.0,
            feedback: 0.5,
            mix: 0.5,
        }
    }
}

const PHASER_STAGES: usize = 4;

/// A phaser: cascaded first-order all-pass stages swept by an LFO, mixed with dry.
#[derive(Debug)]
pub struct Phaser {
    phase: f32,
    rate_hz: f32,
    base_hz: f32,
    range_hz: f32,
    mix: f32,
    x1: [[f32; MAX_CH]; PHASER_STAGES],
    y1: [[f32; MAX_CH]; PHASER_STAGES],
}

impl Phaser {
    pub fn new() -> Self {
        Self {
            phase: 0.0,
            rate_hz: 0.4,
            base_hz: 250.0,
            range_hz: 1800.0,
            mix: 0.5,
            x1: [[0.0; MAX_CH]; PHASER_STAGES],
            y1: [[0.0; MAX_CH]; PHASER_STAGES],
        }
    }
}

impl Default for Phaser {
    fn default() -> Self {
        Self::new()
    }
}

impl DspPlugin for Phaser {
    fn name(&self) -> &str {
        "Phaser"
    }

    fn process(&mut self, samples: &mut [f32], sample_rate: u32, channels: usize) {
        let ch_count = channels.max(1);
        let fs = sample_rate as f32;
        let inc = TAU * self.rate_hz / fs;
        for frame in samples.chunks_exact_mut(ch_count) {
            // The sweep only moves per frame — hoist the `sin`/`tan` out of the
            // channel loop (they used to run once per sample).
            let lfo = 0.5 + 0.5 * self.phase.sin();
            let f = self.base_hz + self.range_hz * lfo;
            let t = (PI * f / fs).tan();
            let a = (t - 1.0) / (t + 1.0);
            for (c, s) in frame.iter_mut().enumerate() {
                let ch = c.min(MAX_CH - 1);
                let dry = *s;
                let mut x = dry;
                for stage in 0..PHASER_STAGES {
                    let y = a * x + self.x1[stage][ch] - a * self.y1[stage][ch];
                    self.x1[stage][ch] = x;
                    self.y1[stage][ch] = y;
                    x = y;
                }
                *s = dry * (1.0 - self.mix) + x * self.mix;
            }
            self.phase += inc;
            if self.phase >= TAU {
                self.phase -= TAU;
            }
        }
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::new("Rate", self.rate_hz, 0.05, 5.0, 0.05, "Hz"),
            Param::new("Depth", self.range_hz, 200.0, 4000.0, 100.0, "Hz"),
            Param::new("Mix", self.mix, 0.0, 1.0, 0.05, ""),
        ]
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            0 => self.rate_hz = value.clamp(0.05, 5.0),
            1 => self.range_hz = value.clamp(200.0, 4000.0),
            2 => self.mix = value.clamp(0.0, 1.0),
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn finite(buf: &[f32]) -> bool {
        buf.iter().all(|s| s.is_finite() && s.abs() < 10.0)
    }

    #[test]
    fn echo_repeats_after_the_delay() {
        let mut e = Echo::new();
        let d = (0.3 * 44_100.0) as usize;
        let mut buf = vec![0.0f32; d + 100];
        buf[0] = 1.0; // mono impulse
        e.process(&mut buf, 44_100, 1);
        // The echo of the impulse appears around `d` samples later.
        assert!(
            buf[d - 2..d + 3].iter().any(|&s| s.abs() > 0.3),
            "expected an echo near the delay time"
        );
    }

    #[test]
    fn modulation_plugins_are_stable_and_change_the_signal() {
        let sine: Vec<f32> = (0..2000).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
        for mut p in [
            Box::new(Chorus::new()) as Box<dyn DspPlugin>,
            Box::new(Flanger::new()),
            Box::new(Phaser::new()),
        ] {
            let mut buf = sine.clone();
            p.process(&mut buf, 44_100, 2);
            assert!(finite(&buf), "{} produced unstable output", p.name());
            assert!(buf != sine, "{} did not change the signal", p.name());
        }
    }
}
