//! Example external wac DSP plugin: a tremolo (amplitude LFO).
//!
//! Build with `cargo build -p wac-plugin-tremolo`, then copy the built library
//! into the user plugin dir:
//! - Linux:   `target/debug/libwac_plugin_tremolo.so`   → `~/.config/wac/plugins/`
//! - Windows: `target\debug\wac_plugin_tremolo.dll`     → `%APPDATA%\wac\plugins\`
//! - macOS:   `target/debug/libwac_plugin_tremolo.dylib`→ `~/.config/wac/plugins/`

use std::f32::consts::TAU;

use dsp::DspPlugin;

struct Tremolo {
    phase: f32,
    rate_hz: f32,
    depth: f32,
}

impl Tremolo {
    fn new() -> Self {
        Self {
            phase: 0.0,
            rate_hz: 5.0,
            depth: 0.8,
        }
    }
}

impl DspPlugin for Tremolo {
    fn name(&self) -> &str {
        "Tremolo (example)"
    }

    fn process(&mut self, samples: &mut [f32], sample_rate: u32, _channels: usize) {
        let inc = TAU * self.rate_hz / sample_rate as f32;
        for s in samples {
            let lfo = 1.0 - self.depth * (0.5 - 0.5 * self.phase.cos());
            *s *= lfo;
            self.phase += inc;
            if self.phase >= TAU {
                self.phase -= TAU;
            }
        }
    }
}

dsp::export_plugin!(Tremolo::new());
