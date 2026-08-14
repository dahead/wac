//! Per-frame sound analysis — the port of `CPluginShell::AnalyzeNewSound`
//! (pluginshell.cpp) plus MilkDrop's own `mysound` pass (plugin.cpp).
//!
//! Two spectra come out of the same [`Fft`] configuration each frame:
//! - [`Sound::spectrum`] (`m_sound.fSpectrum`) — the FFT of the *damped*
//!   waveform (`0.5·(w[i]+w[i-1])`), per channel. This is what custom waves
//!   with `bSpectrum=1` read (× 0.15 in DrawCustomWaves).
//! - `fSpecLeft` (`mysound`) — the FFT of the *raw* left channel, summed into
//!   three bands over the bottom half of the spectrum and normalized by
//!   damped running averages into `imm_rel`/`avg_rel`, which is exactly what
//!   the `bass`/`mid`/`treb`(+`_att`) preset vars and the hard-cut loudness
//!   trigger are in the original.

use vis_api::VisData;

use crate::fft::Fft;

/// `MY_FFT_SAMPLES` / `NUM_FREQUENCIES` — both 512 in the original.
pub const NUM_FREQUENCIES: usize = 512;
/// Waveform samples per channel per frame (Winamp's fixed 576).
const SAMPLES_IN: usize = 576;

pub struct Sound {
    /// One FFT object serves both passes: the shell's `m_fftobj` and
    /// MilkDrop's `myfft` are initialized identically (`Init(576, 512)`,
    /// equalize on, envelope power 1.0).
    fft: Fft,
    /// `m_sound.fWaveform` — the waveform as ±128-range floats.
    pub waveform: [[f32; SAMPLES_IN]; 2],
    /// `m_sound.fSpectrum` — equalized FFT magnitudes of the damped waveform.
    pub spectrum: [[f32; NUM_FREQUENCIES]; 2],
    /// `mysound.fSpecLeft` — un-damped left-channel FFT for the band levels.
    spec_left: [f32; NUM_FREQUENCIES],
    // mysound band state: bass/mid/treb sums and their damped averages.
    imm: [f32; 3],
    avg: [f32; 3],
    long_avg: [f32; 3],
    imm_rel: [f32; 3],
    avg_rel: [f32; 3],
    /// `GetFrame()` — the long-average warms up fast for the first 50 frames.
    frame: u64,
}

impl Default for Sound {
    fn default() -> Self {
        Self {
            fft: Fft::new(SAMPLES_IN, NUM_FREQUENCIES, true, 1.0),
            waveform: [[0.0; SAMPLES_IN]; 2],
            spectrum: [[0.0; NUM_FREQUENCIES]; 2],
            spec_left: [0.0; NUM_FREQUENCIES],
            imm: [0.0; 3],
            avg: [0.0; 3],
            long_avg: [0.0; 3],
            // Silence reads as "average loudness" (the original's guard
            // yields 1.0 whenever the long average is ~0).
            imm_rel: [1.0; 3],
            avg_rel: [1.0; 3],
            frame: 0,
        }
    }
}

impl std::fmt::Debug for Sound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Sound")
            .field("imm_rel", &self.imm_rel)
            .field("avg_rel", &self.avg_rel)
            .finish_non_exhaustive()
    }
}

impl Sound {
    /// Analyze one frame of host audio (AnalyzeNewSound + the mysound pass).
    // The index loop mirrors the original's `old_i` damping walk.
    #[allow(clippy::needless_range_loop)]
    pub fn update(&mut self, data: &VisData, fps: f64) {
        let fps = fps as f32;
        let mut temp_wave = [[0f32; SAMPLES_IN]; 2];
        let mut old_i = 0usize;
        for i in 0..SAMPLES_IN {
            // The host's waveform bytes are offset-binary (128 = zero), so
            // recentring is a plain subtract; the original XOR-decoded
            // Winamp's signed-char bytes to the same ±128 float range.
            self.waveform[0][i] = data.waveform[0][i] as f32 - 128.0;
            self.waveform[1][i] = data.waveform[1][i] as f32 - 128.0;
            // Damp the input into the FFT a bit, to reduce high-frequency
            // noise (the first sample pairs with itself: old_i starts at 0).
            temp_wave[0][i] = 0.5 * (self.waveform[0][i] + self.waveform[0][old_i]);
            temp_wave[1][i] = 0.5 * (self.waveform[1][i] + self.waveform[1][old_i]);
            old_i = i;
        }
        self.fft
            .time_to_frequency_domain(&temp_wave[0], &mut self.spectrum[0]);
        self.fft
            .time_to_frequency_domain(&temp_wave[1], &mut self.spectrum[1]);

        // mysound: its own FFT of the raw (un-damped) left channel.
        let raw_left = self.waveform[0];
        self.fft
            .time_to_frequency_domain(&raw_left, &mut self.spec_left);

        // Sum into 3 bands — only the bottom half of the spectrum (hence /6).
        for (i, imm) in self.imm.iter_mut().enumerate() {
            let start = NUM_FREQUENCIES * i / 6;
            let end = NUM_FREQUENCIES * (i + 1) / 6;
            *imm = self.spec_left[start..end].iter().sum();
        }

        // Temporal blending into attenuated + long-term averages, then the
        // *relative-to-the-past* levels the presets actually see.
        for i in 0..3 {
            let rate = if self.imm[i] > self.avg[i] { 0.2 } else { 0.5 };
            let rate = adjust_rate_to_fps(rate, 30.0, fps);
            self.avg[i] = self.avg[i] * rate + self.imm[i] * (1.0 - rate);

            let rate = if self.frame < 50 { 0.9 } else { 0.992 };
            let rate = adjust_rate_to_fps(rate, 30.0, fps);
            self.long_avg[i] = self.long_avg[i] * rate + self.imm[i] * (1.0 - rate);

            if self.long_avg[i].abs() < 0.001 {
                self.imm_rel[i] = 1.0;
                self.avg_rel[i] = 1.0;
            } else {
                self.imm_rel[i] = self.imm[i] / self.long_avg[i];
                self.avg_rel[i] = self.avg[i] / self.long_avg[i];
            }
        }
        self.frame += 1;
    }

    // The preset-visible levels: `imm_rel` / `avg_rel` (1.0 ≈ the song's
    // running average; ~0.9 quiet, ~1.1 loud).
    pub fn bass(&self) -> f64 {
        self.imm_rel[0] as f64
    }
    pub fn mid(&self) -> f64 {
        self.imm_rel[1] as f64
    }
    pub fn treb(&self) -> f64 {
        self.imm_rel[2] as f64
    }
    pub fn bass_att(&self) -> f64 {
        self.avg_rel[0] as f64
    }
    pub fn mid_att(&self) -> f64 {
        self.avg_rel[1] as f64
    }
    pub fn treb_att(&self) -> f64 {
        self.avg_rel[2] as f64
    }
}

/// `AdjustRateToFPS` (utility.cpp): re-expresses a per-frame decay rate tuned
/// at `ref_fps` as the equivalent rate at `actual_fps`.
fn adjust_rate_to_fps(rate: f32, ref_fps: f32, actual_fps: f32) -> f32 {
    rate.powf(ref_fps).powf(1.0 / actual_fps)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loud_frame() -> VisData {
        let mut d = VisData::default();
        for i in 0..vis_api::VIS_POINTS {
            // ~24 cycles over the FFT window → deep in the bass band.
            let s = (i as f64 * 0.15).sin();
            d.waveform[0][i] = (128.0 + s * 90.0) as u8;
            d.waveform[1][i] = (128.0 - s * 90.0) as u8;
        }
        d
    }

    #[test]
    fn silence_reads_as_average_loudness() {
        let mut s = Sound::default();
        for _ in 0..30 {
            s.update(&VisData::default(), 60.0);
        }
        for band in 0..3 {
            assert_eq!(s.imm_rel[band], 1.0);
            assert_eq!(s.avg_rel[band], 1.0);
        }
    }

    #[test]
    fn loud_bass_after_silence_spikes_bass_rel() {
        let mut s = Sound::default();
        for _ in 0..60 {
            s.update(&VisData::default(), 60.0);
        }
        s.update(&loud_frame(), 60.0);
        assert!(s.bass() > 10.0, "bass_rel should spike, got {}", s.bass());
        // The levels are *relative to the past*: a steady tone converges back
        // toward 1.0 as the long average catches up.
        for _ in 0..600 {
            s.update(&loud_frame(), 60.0);
        }
        assert!(
            s.bass() < 1.5,
            "steady tone should normalize, got {}",
            s.bass()
        );
        // In absolute terms the tone is bass: the bass band dominates raw imm.
        assert!(
            s.imm[0] > s.imm[2] * 4.0,
            "raw bass sum should dominate treble"
        );
    }

    #[test]
    fn spectrum_lights_the_tone_bin() {
        let mut s = Sound::default();
        s.update(&loud_frame(), 60.0);
        // 0.15 rad/sample → bin 0.15/(2π)·1024 ≈ 24.
        let peak = s.spectrum[0]
            .iter()
            .enumerate()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .unwrap()
            .0;
        assert!(
            (peak as i32 - 24).abs() <= 2,
            "peak at bin {peak}, expected ~24"
        );
    }
}
