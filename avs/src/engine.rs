//! The windowing-independent AVS engine: owns the preset (root effect list),
//! the framebuffer, the beat detector, and frame timing. [`AvsEngine::render`]
//! advances one frame and returns the pixels to present, so it can be driven by
//! the real plugin window *or* by a headless test/PNG dump.

use vis_api::VisData;

use crate::beat::BeatDetector;
use crate::effect::{Effect, EffectList, Frame};
use crate::effects::{FadeOut, SetRenderMode, Superscope};
use crate::framebuffer::Framebuffer;

#[derive(Debug)]
pub struct AvsEngine {
    pub fb: Framebuffer,
    preset: EffectList,
    beat: BeatDetector,
    frame: u64,
    time: f64,
}

impl AvsEngine {
    /// New engine with the built-in default preset (faded spiral superscope).
    pub fn new(w: usize, h: usize) -> Self {
        Self {
            fb: Framebuffer::new(w, h),
            preset: Self::default_preset(),
            beat: BeatDetector::new(),
            frame: 0,
            time: 0.0,
        }
    }

    /// The fallback shown when no `.avs` preset is loaded: an audio-reactive
    /// oscilloscope (flat on silence) with trails — not the old time-driven spin.
    pub fn default_preset() -> EffectList {
        let mut list = EffectList::new();
        list.push(Box::new(SetRenderMode {
            enabled: true,
            blend: crate::blend::Blend::Additive,
            line_width: 1,
        }));
        list.push(Box::new(FadeOut {
            amount: 16,
            target: 0,
        }));
        list.push(Box::new(Superscope::audio_oscilloscope()));
        list
    }

    /// Replace the running preset.
    pub fn set_preset(&mut self, preset: EffectList) {
        self.preset = preset;
        self.frame = 0;
        self.time = 0.0;
        self.fb.fill(0);
    }

    pub fn resize(&mut self, w: usize, h: usize) {
        self.fb.resize(w, h);
    }

    /// Advance one frame using `data` and the elapsed `dt` seconds, returning the
    /// pixels to present (`0x00RRGGBB`).
    pub fn render(&mut self, data: &VisData, dt: f64) -> &[u32] {
        let is_beat = self.beat.update(data);
        self.time += dt;
        // The global line-blend ("render mode") is persistent state, as in the
        // original: a Set Render Mode effect re-asserts it each frame it runs,
        // and presets without one inherit whatever was last set.
        let f = Frame {
            data,
            is_beat,
            frame: self.frame,
            time: self.time,
        };
        self.preset.render(&f, &mut self.fb);
        self.frame += 1;
        &self.fb.current
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A synthetic frame with a full-scale sine in the waveform.
    fn sine_frame() -> VisData {
        let mut d = VisData::default();
        for ch in 0..2 {
            for (i, s) in d.waveform[ch].iter_mut().enumerate() {
                let v = (i as f64 * 0.2).sin();
                *s = (128.0 + v * 100.0) as u8;
            }
            d.spectrum[ch][4] = 200;
        }
        d
    }

    #[test]
    fn default_preset_draws_something() {
        let mut e = AvsEngine::new(128, 96);
        let d = sine_frame();
        for _ in 0..30 {
            e.render(&d, 1.0 / 30.0);
        }
        let lit = e.fb.current.iter().filter(|&&p| p != 0).count();
        assert!(lit > 0, "default superscope should light some pixels");
    }
}
