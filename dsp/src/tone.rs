//! Tone / character plugins: bit-crusher, overdrive, and bass/treble shelves.

use crate::biquad::Biquad;
use crate::{DspPlugin, Param};

const MAX_CH: usize = 8;

/// Lo-fi effect: quantizes to fewer bits and holds samples (sample-rate decimation).
#[derive(Debug)]
pub struct Bitcrusher {
    /// Quantization levels per side (2^(bits-1)).
    levels: f32,
    /// Decimation factor: latch a fresh sample every `decim` frames.
    decim: usize,
    held: [f32; MAX_CH],
    group: usize,
    latch: bool,
}

impl Bitcrusher {
    /// `bits` = quantization depth, `decim` = sample-and-hold factor.
    pub fn new(bits: u32, decim: usize) -> Self {
        Self {
            levels: 2f32.powi(bits as i32 - 1),
            decim: decim.max(1),
            held: [0.0; MAX_CH],
            group: 0,
            latch: true,
        }
    }
}

impl Default for Bitcrusher {
    fn default() -> Self {
        Self::new(8, 4)
    }
}

impl DspPlugin for Bitcrusher {
    fn name(&self) -> &str {
        "Bitcrusher"
    }

    fn process(&mut self, samples: &mut [f32], _sample_rate: u32, channels: usize) {
        let ch_count = channels.max(1);
        for (i, s) in samples.iter_mut().enumerate() {
            let ch = (i % ch_count).min(MAX_CH - 1);
            if ch == 0 {
                self.latch = self.group == 0;
                self.group = (self.group + 1) % self.decim;
            }
            if self.latch {
                self.held[ch] = (*s * self.levels).round() / self.levels;
            }
            *s = self.held[ch];
        }
    }

    fn params(&self) -> Vec<Param> {
        vec![
            Param::new("Bits", self.levels.log2() + 1.0, 2.0, 16.0, 1.0, ""),
            Param::new("Reduce", self.decim as f32, 1.0, 32.0, 1.0, "x"),
        ]
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            0 => self.levels = 2f32.powf(value.clamp(2.0, 16.0) - 1.0),
            1 => self.decim = (value.round() as usize).clamp(1, 32),
            _ => {}
        }
    }
}

/// Soft-clipping overdrive (a `tanh` waveshaper). Output stays within ±1.
#[derive(Debug, Clone, Copy)]
pub struct Overdrive {
    drive: f32,
}

impl Overdrive {
    pub fn new(drive: f32) -> Self {
        Self { drive }
    }
}

impl Default for Overdrive {
    fn default() -> Self {
        Self::new(3.0)
    }
}

impl DspPlugin for Overdrive {
    fn name(&self) -> &str {
        "Overdrive"
    }

    fn process(&mut self, samples: &mut [f32], _sample_rate: u32, _channels: usize) {
        for s in samples {
            *s = (*s * self.drive).tanh();
        }
    }

    fn params(&self) -> Vec<Param> {
        vec![Param::new("Drive", self.drive, 1.0, 20.0, 0.5, "")]
    }

    fn set_param(&mut self, index: usize, value: f32) {
        if index == 0 {
            self.drive = value.clamp(1.0, 20.0);
        }
    }
}

/// A shelving-EQ plugin whose biquad is (re)built lazily once the sample rate is
/// known. `high = true` is a treble shelf, otherwise a bass shelf.
#[derive(Debug)]
pub struct Shelf {
    name: &'static str,
    freq: f32,
    gain_db: f32,
    high: bool,
    filter: Option<Biquad>,
    built_fs: u32,
}

impl Shelf {
    fn ensure(&mut self, fs: u32) {
        if self.filter.is_none() || self.built_fs != fs {
            self.filter = Some(if self.high {
                Biquad::high_shelf(fs, self.freq, self.gain_db)
            } else {
                Biquad::low_shelf(fs, self.freq, self.gain_db)
            });
            self.built_fs = fs;
        }
    }
}

impl DspPlugin for Shelf {
    fn name(&self) -> &str {
        self.name
    }

    fn process(&mut self, samples: &mut [f32], sample_rate: u32, channels: usize) {
        self.ensure(sample_rate);
        if let Some(f) = self.filter.as_mut() {
            f.process(samples, channels);
        }
    }

    fn params(&self) -> Vec<Param> {
        let fmax = if self.high { 12000.0 } else { 500.0 };
        let fmin = if self.high { 1000.0 } else { 40.0 };
        let fstep = if self.high { 250.0 } else { 10.0 };
        vec![
            Param::new("Gain", self.gain_db, -12.0, 12.0, 1.0, "dB"),
            Param::new("Freq", self.freq, fmin, fmax, fstep, "Hz"),
        ]
    }

    fn set_param(&mut self, index: usize, value: f32) {
        match index {
            0 => self.gain_db = value.clamp(-12.0, 12.0),
            1 => self.freq = value.max(10.0),
            _ => return,
        }
        self.filter = None; // force a rebuild with the new coefficients
    }
}

/// A bass-boost shelf (+8 dB below ~120 Hz).
#[derive(Debug)]
pub struct BassBoost;

impl BassBoost {
    #[allow(clippy::new_ret_no_self)]
    pub fn new() -> Shelf {
        Shelf {
            name: "Bass Boost",
            freq: 120.0,
            gain_db: 8.0,
            high: false,
            filter: None,
            built_fs: 0,
        }
    }
}

/// A treble-boost shelf (+8 dB above ~3 kHz).
#[derive(Debug)]
pub struct TrebleBoost;

impl TrebleBoost {
    #[allow(clippy::new_ret_no_self)]
    pub fn new() -> Shelf {
        Shelf {
            name: "Treble Boost",
            freq: 3000.0,
            gain_db: 8.0,
            high: true,
            filter: None,
            built_fs: 0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bitcrusher_quantizes_and_holds() {
        let mut bc = Bitcrusher::new(4, 4); // 8 levels/side, hold 4 frames
        // Mono ramp; with decim=4 the first value latches and repeats 4×.
        let mut buf: Vec<f32> = (0..8).map(|i| i as f32 * 0.1).collect();
        let first = (buf[0] * 8.0).round() / 8.0;
        bc.process(&mut buf, 44_100, 1);
        assert!(buf[..4].iter().all(|&s| s == first), "held for 4 frames");
        // Every output is a multiple of 1/8 (quantized).
        assert!(
            buf.iter()
                .all(|&s| (s * 8.0 - (s * 8.0).round()).abs() < 1e-4)
        );
    }

    #[test]
    fn overdrive_is_bounded_and_amplifies_small_signals() {
        let mut od = Overdrive::new(3.0);
        let mut loud = [10.0f32, -10.0];
        od.process(&mut loud, 44_100, 2);
        assert!(loud.iter().all(|&s| s.abs() <= 1.0), "clipped to ±1");
        // A small input is boosted (drive 3 ⇒ slope > 1 near zero).
        let mut quiet = [0.05f32];
        od.process(&mut quiet, 44_100, 1);
        assert!(quiet[0] > 0.05);
    }

    #[test]
    fn bass_boost_lifts_dc_treble_does_not() {
        let mut bass = BassBoost::new();
        let mut buf = vec![1.0f32; 4000];
        bass.process(&mut buf, 44_100, 1);
        // DC (lowest frequency) settles toward the shelf's linear gain ≈ 2.51.
        let settled = buf[3999];
        assert!(
            (settled - 2.51).abs() < 0.2,
            "bass DC gain ~2.51, got {settled}"
        );

        let mut treble = TrebleBoost::new();
        let mut buf2 = vec![1.0f32; 4000];
        treble.process(&mut buf2, 44_100, 1);
        // A high shelf leaves DC essentially unchanged.
        assert!((buf2[3999] - 1.0).abs() < 0.1);
    }
}
