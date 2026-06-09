//! Beat detection. AVS's own detector (`bpm.cpp`) watches the waveform energy
//! and flags a beat when the instantaneous energy jumps above a decaying
//! threshold, with a refractory gap so a single hit doesn't retrigger. This is
//! a faithful-in-spirit port: energy-vs-running-average with a hold-off.

use vis_api::{VIS_POINTS, VisData};

#[derive(Debug)]
pub struct BeatDetector {
    /// Smoothed running energy.
    avg: f64,
    /// Frames since the last detected beat (refractory counter).
    since: u32,
}

impl Default for BeatDetector {
    fn default() -> Self {
        Self { avg: 0.0, since: 0 }
    }
}

impl BeatDetector {
    pub fn new() -> Self {
        Self::default()
    }

    /// Feed one frame; returns whether this frame is a beat.
    pub fn update(&mut self, data: &VisData) -> bool {
        // Instantaneous energy from the waveform (deviation from the 128 zero line).
        let mut energy = 0.0f64;
        for ch in 0..data.channels.clamp(1, 2) as usize {
            for &s in &data.waveform[ch][..VIS_POINTS] {
                let v = (s as f64 - 128.0) / 128.0;
                energy += v * v;
            }
        }
        energy /= VIS_POINTS as f64;

        self.since = self.since.saturating_add(1);
        // Beat when energy clearly exceeds the running average and we're past the
        // refractory window (~ avoids machine-gun retriggers; ≈140ms at 30–60fps).
        let beat = energy > self.avg * 1.4 && energy > 0.002 && self.since > 8;
        if beat {
            self.since = 0;
        }
        // Decay the average toward the current energy.
        self.avg = self.avg * 0.95 + energy * 0.05;
        beat
    }
}
