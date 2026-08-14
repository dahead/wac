//! The MilkDrop EEL variable registry (one [`eel::Context`] per loaded preset,
//! shared by the init/frame/pixel code blocks) and the bass/mid/treb audio
//! levels the equations read.

use eel::{Context, VarRef};
use vis_api::{VIS_POINTS, VisData};

use crate::preset::MilkPreset;

/// Per-frame writable variables that reset to their preset defaults at the top
/// of every frame, listed as (EEL name, `.milk` scalar key, default, lerp).
/// MilkDrop semantics: `per_frame` starts from the preset's base values each
/// frame, not from last frame's results. `lerp` marks the fields that are
/// `CBlendableFloat` in the original — during a preset blend their *defaults*
/// ramp linearly from the old preset's value to the new one's; the rest
/// (pixel-motion vars, which blend via the UV mesh, plus ints/bools) snap to
/// the new preset's value instantly (`eval(-1)`).
const FRAME_VARS: &[(&str, &str, f64, bool)] = &[
    ("zoom", "zoom", 1.0, false),
    ("zoomexp", "fzoomexponent", 1.0, false),
    ("rot", "rot", 0.0, false),
    ("warp", "warp", 1.0, false),
    ("cx", "cx", 0.5, false),
    ("cy", "cy", 0.5, false),
    ("dx", "dx", 0.0, false),
    ("dy", "dy", 0.0, false),
    ("sx", "sx", 1.0, false),
    ("sy", "sy", 1.0, false),
    ("decay", "fdecay", 0.98, true),
    ("gamma", "fgammaadj", 2.0, true),
    ("wave_mode", "nwavemode", 0.0, false),
    ("wave_x", "wave_x", 0.5, true),
    ("wave_y", "wave_y", 0.5, true),
    ("wave_r", "wave_r", 1.0, true),
    ("wave_g", "wave_g", 1.0, true),
    ("wave_b", "wave_b", 1.0, true),
    ("wave_a", "fwavealpha", 0.8, true),
    ("wave_mystery", "fwaveparam", 0.0, true),
    ("wave_usedots", "bwavedots", 0.0, false),
    ("wave_thick", "bwavethick", 0.0, false),
    ("wave_additive", "badditivewaves", 0.0, false),
    ("wave_brighten", "bmaximizewavecolor", 1.0, false),
    ("ob_size", "ob_size", 0.01, true),
    ("ob_r", "ob_r", 0.0, true),
    ("ob_g", "ob_g", 0.0, true),
    ("ob_b", "ob_b", 0.0, true),
    ("ob_a", "ob_a", 0.0, true),
    ("ib_size", "ib_size", 0.01, true),
    ("ib_r", "ib_r", 0.25, true),
    ("ib_g", "ib_g", 0.25, true),
    ("ib_b", "ib_b", 0.25, true),
    ("ib_a", "ib_a", 0.0, true),
    ("mv_x", "nmotionvectorsx", 12.0, true),
    ("mv_y", "nmotionvectorsy", 9.0, true),
    ("mv_dx", "mv_dx", 0.0, true),
    ("mv_dy", "mv_dy", 0.0, true),
    ("mv_l", "mv_l", 0.9, true),
    ("mv_r", "mv_r", 1.0, true),
    ("mv_g", "mv_g", 1.0, true),
    ("mv_b", "mv_b", 1.0, true),
    ("mv_a", "mv_a", 1.0, true),
    ("echo_zoom", "fvideoechozoom", 2.0, true),
    ("echo_alpha", "fvideoechoalpha", 0.0, true),
    ("echo_orient", "nvideoechoorientation", 0.0, false),
    ("darken_center", "bdarkencenter", 0.0, false),
    ("wrap", "btexwrap", 1.0, false),
    ("invert", "binvert", 0.0, false),
    ("brighten", "bbrighten", 0.0, false),
    ("darken", "bdarken", 0.0, false),
    ("solarize", "bsolarize", 0.0, false),
    ("monitor", "monitor", 0.0, false),
];

/// The variable registry for one preset. Also carries the per-frame defaults
/// (preset scalars resolved against `FRAME_VARS`) and the `q1..q8` values
/// captured after `per_frame_init` ran.
pub struct Vars {
    pub ctx: Context,
    /// `FRAME_VARS` refs, parallel to that table.
    frame_vars: Vec<VarRef>,
    /// Per-frame default value for each `frame_vars` entry.
    frame_defaults: Vec<f64>,
    // Read-only inputs.
    pub time: VarRef,
    pub fps: VarRef,
    pub frame: VarRef,
    pub progress: VarRef,
    pub bass: VarRef,
    pub mid: VarRef,
    pub treb: VarRef,
    pub bass_att: VarRef,
    pub mid_att: VarRef,
    pub treb_att: VarRef,
    pub meshx: VarRef,
    pub meshy: VarRef,
    pub pixelsx: VarRef,
    pub pixelsy: VarRef,
    pub aspectx: VarRef,
    pub aspecty: VarRef,
    // Per-pixel inputs.
    pub x: VarRef,
    pub y: VarRef,
    pub rad: VarRef,
    pub ang: VarRef,
    /// `q1..q8`, reset to their post-init values at the top of each frame.
    pub q: Vec<VarRef>,
    pub q_init: [f64; 8],
    // Warp-relevant refs the engine reads back per vertex.
    pub zoom: VarRef,
    pub zoomexp: VarRef,
    pub rot: VarRef,
    pub warp: VarRef,
    pub cx: VarRef,
    pub cy: VarRef,
    pub dx: VarRef,
    pub dy: VarRef,
    pub sx: VarRef,
    pub sy: VarRef,
}

impl std::fmt::Debug for Vars {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Vars").finish_non_exhaustive()
    }
}

impl Vars {
    /// Fresh registry with per-frame defaults resolved from `preset`.
    pub fn new(preset: &MilkPreset) -> Self {
        let mut ctx = Context::new();
        let mut frame_vars = Vec::with_capacity(FRAME_VARS.len());
        let mut frame_defaults = Vec::with_capacity(FRAME_VARS.len());
        for (name, key, default, _) in FRAME_VARS {
            frame_vars.push(ctx.var(name));
            frame_defaults.push(preset.get(key, *default));
        }
        let q = (1..=8).map(|i| ctx.var(&format!("q{i}"))).collect();
        let mut r = |n: &str| ctx.var(n);
        Self {
            time: r("time"),
            fps: r("fps"),
            frame: r("frame"),
            progress: r("progress"),
            bass: r("bass"),
            mid: r("mid"),
            treb: r("treb"),
            bass_att: r("bass_att"),
            mid_att: r("mid_att"),
            treb_att: r("treb_att"),
            meshx: r("meshx"),
            meshy: r("meshy"),
            pixelsx: r("pixelsx"),
            pixelsy: r("pixelsy"),
            aspectx: r("aspectx"),
            aspecty: r("aspecty"),
            x: r("x"),
            y: r("y"),
            rad: r("rad"),
            ang: r("ang"),
            zoom: r("zoom"),
            zoomexp: r("zoomexp"),
            rot: r("rot"),
            warp: r("warp"),
            cx: r("cx"),
            cy: r("cy"),
            dx: r("dx"),
            dy: r("dy"),
            sx: r("sx"),
            sy: r("sy"),
            q,
            q_init: [0.0; 8],
            frame_vars,
            frame_defaults,
            ctx,
        }
    }

    /// Reset every per-frame variable to its preset default and `q1..q8` to
    /// their post-init values (MilkDrop's top-of-frame state).
    pub fn reset_frame(&mut self) {
        for (v, d) in self.frame_vars.iter().zip(&self.frame_defaults) {
            self.ctx.set(*v, *d);
        }
        for (v, d) in self.q.iter().zip(&self.q_init) {
            self.ctx.set(*v, *d);
        }
    }

    /// Like [`reset_frame`](Self::reset_frame), but the `CBlendableFloat`
    /// defaults ramp linearly from the old preset's value over the blend
    /// (`lerp_mix` = 0 at blend start, 1 at the end); the rest snap to the
    /// new preset's value — the original's `eval(GetTime())` vs `eval(-1)`.
    pub fn reset_frame_blended(&mut self, old: &Vars, lerp_mix: f64) {
        for (i, ((v, d), (_, _, _, lerp))) in self
            .frame_vars
            .iter()
            .zip(&self.frame_defaults)
            .zip(FRAME_VARS)
            .enumerate()
        {
            let val = if *lerp {
                old.frame_defaults[i] * (1.0 - lerp_mix) + *d * lerp_mix
            } else {
                *d
            };
            self.ctx.set(*v, val);
        }
        for (v, d) in self.q.iter().zip(&self.q_init) {
            self.ctx.set(*v, *d);
        }
    }

    /// Capture `q1..q8` (called once, right after `per_frame_init` runs).
    pub fn capture_q_init(&mut self) {
        for (i, v) in self.q.iter().enumerate() {
            self.q_init[i] = self.ctx.get(*v);
        }
    }

    /// Read a named per-frame value back out (post-`per_frame`).
    pub fn get_named(&self, name: &str) -> f64 {
        let i = FRAME_VARS.iter().position(|(n, ..)| *n == name);
        i.map(|i| self.ctx.get(self.frame_vars[i])).unwrap_or(0.0)
    }

    /// Overwrite a named per-frame value (the blend mixer writes the blended
    /// results back into the current preset's vars, like the original
    /// overwrites `m_pState->var_pf_*`).
    pub fn set_named(&mut self, name: &str, val: f64) {
        if let Some(i) = FRAME_VARS.iter().position(|(n, ..)| *n == name) {
            self.ctx.set(self.frame_vars[i], val);
        }
    }
}

/// The read-only per-frame inputs shared with the custom-wave/shape EEL
/// contexts (each has its own variable registry, seeded from these every
/// frame, exactly like the original's per-wave NSEEL VMs).
#[derive(Debug, Clone, Copy, Default)]
pub struct FrameInputs {
    pub time: f64,
    pub fps: f64,
    pub frame: f64,
    pub progress: f64,
    pub bass: f64,
    pub mid: f64,
    pub treb: f64,
    pub bass_att: f64,
    pub mid_att: f64,
    pub treb_att: f64,
    /// The main context's `q1..q8` as of *after* the preset's `per_frame`
    /// code ran (that's what the original copies into each wave/shape VM).
    pub q: [f64; 8],
}

/// Bass/mid/treb levels derived from the host's 576-point spectrum, normalized
/// so each hovers around 1.0 (MilkDrop convention), plus attenuated (smoothed)
/// versions.
#[derive(Debug, Clone)]
pub struct AudioLevels {
    /// Long-running per-band average the immediate value is normalized by.
    long_avg: [f64; 3],
    /// Smoothed (attenuated) normalized levels.
    att: [f64; 3],
    /// Immediate normalized levels.
    pub imm: [f64; 3],
}

impl Default for AudioLevels {
    fn default() -> Self {
        Self {
            long_avg: [0.1; 3],
            att: [1.0; 3],
            imm: [1.0; 3],
        }
    }
}

impl AudioLevels {
    /// Band edges in spectrum bins (bass / mid / treb).
    const BANDS: [(usize, usize); 3] = [(0, 24), (24, 140), (140, 480)];

    pub fn update(&mut self, data: &VisData) {
        for (b, (lo, hi)) in Self::BANDS.iter().enumerate() {
            let mut sum = 0.0;
            for i in *lo..(*hi).min(VIS_POINTS) {
                sum += (data.spectrum[0][i] as f64 + data.spectrum[1][i] as f64) * 0.5;
            }
            let raw = sum / (hi - lo) as f64 / 255.0;
            // Slow-moving long average keeps imm centred on ~1.0 whatever the
            // material's overall loudness (MilkDrop does the same).
            self.long_avg[b] = self.long_avg[b] * 0.992 + raw * 0.008;
            self.imm[b] = raw / self.long_avg[b].max(0.001);
            self.att[b] = self.att[b] * 0.8 + self.imm[b] * 0.2;
        }
    }

    pub fn bass(&self) -> f64 {
        self.imm[0]
    }
    pub fn mid(&self) -> f64 {
        self.imm[1]
    }
    pub fn treb(&self) -> f64 {
        self.imm[2]
    }
    pub fn bass_att(&self) -> f64 {
        self.att[0]
    }
    pub fn mid_att(&self) -> f64 {
        self.att[1]
    }
    pub fn treb_att(&self) -> f64 {
        self.att[2]
    }
}
