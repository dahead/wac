//! One loaded preset's live state — variables, compiled EEL blocks, and the
//! custom wave/shape contexts. During a soft cut the engine runs *two* of
//! these (the original's `m_pState` / `m_pOldState`) and blends the results.

use std::sync::Arc;

use eel::Program;
use vis_api::VisData;

use crate::blend::Rng;
use crate::custom_shape::CustomShape;
use crate::custom_wave::CustomWave;
use crate::md2::Md2Preset;
use crate::preset::MilkPreset;
use crate::sound::Sound;
use crate::vars::{FrameInputs, Vars};
use crate::warp::{MESH_X, MESH_Y};

pub struct PresetRuntime {
    pub preset: MilkPreset,
    pub vars: Vars,
    pub prog_frame: Program,
    pub prog_pixel: Program,
    /// Enabled `wavecode_N` / `shapecode_N` blocks, each with its own EEL
    /// context (built at preset load).
    pub custom_waves: Vec<CustomWave>,
    pub custom_shapes: Vec<CustomShape>,
    /// Statics captured for blend special-casing (the original's
    /// `m_nWaveMode` / `m_fVideoEchoAlpha` / `m_nVideoEchoOrientation`).
    pub wave_mode: i32,
    pub echo_alpha_default: f64,
    pub echo_orient: i32,
    /// When this preset was loaded (engine time) — drives the shader
    /// pipeline's per-preset `time` uniform.
    pub start_time: f64,
    /// MilkDrop 2 shader state (generated default shaders for MD1 presets —
    /// the GPU path always runs the shader pipeline, like the original).
    pub md2: Arc<Md2Preset>,
}

impl std::fmt::Debug for PresetRuntime {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PresetRuntime").finish_non_exhaustive()
    }
}

impl PresetRuntime {
    /// Load a parsed preset: fresh variable state, compile the three blocks,
    /// run `per_frame_init`, capture `q1..q8`, and build the custom
    /// wave/shape contexts (their init code runs now, seeing the post-init
    /// q values — the original's RecompileExpressions at load).
    pub fn new(
        preset: MilkPreset,
        levels: &Sound,
        time: f64,
        rng: &mut Rng,
    ) -> Result<Self, String> {
        let md2 = Md2Preset::from_preset(&preset, rng);
        let mut vars = Vars::new(&preset);
        // Each block compiles independently; a bad one becomes a no-op and the
        // preset still loads (the original's failed NSEEL codehandle is 0 and
        // simply never runs).
        let block = |ctx: &mut eel::Context, src: &str, what: &str| {
            ctx.compile(src).unwrap_or_else(|e| {
                tracing::warn!("milkdrop: {what} failed to compile ({e}); block disabled");
                ctx.compile("").expect("empty program compiles")
            })
        };
        let prog_init = block(&mut vars.ctx, &preset.per_frame_init, "per_frame_init");
        let prog_frame = block(&mut vars.ctx, &preset.per_frame, "per_frame");
        let prog_pixel = block(&mut vars.ctx, &preset.per_pixel, "per_pixel");

        vars.reset_frame();
        seed_inputs(&mut vars, levels, 1, 1, time, 60.0, 0, 0.0);
        vars.ctx.exec(&prog_init, &VisData::default());
        vars.capture_q_init();

        let load_inputs = FrameInputs {
            time,
            fps: 60.0,
            bass: 1.0,
            mid: 1.0,
            treb: 1.0,
            bass_att: 1.0,
            mid_att: 1.0,
            treb_att: 1.0,
            q: vars.q_init,
            ..FrameInputs::default()
        };
        let custom_waves = preset
            .waves
            .iter()
            .filter(|c| c.enabled)
            .map(|c| CustomWave::new(c, &load_inputs))
            .collect();
        let custom_shapes = preset
            .shapes
            .iter()
            .filter(|c| c.enabled)
            .map(|c| CustomShape::new(c, &load_inputs))
            .collect();

        Ok(Self {
            md2,
            wave_mode: preset.get("nwavemode", 0.0) as i32,
            echo_alpha_default: preset.get("fvideoechoalpha", 0.0),
            echo_orient: preset.get("nvideoechoorientation", 0.0) as i32,
            start_time: time,
            preset,
            vars,
            prog_frame,
            prog_pixel,
            custom_waves,
            custom_shapes,
        })
    }

    /// Top-of-frame: reset vars to defaults (lerped against `blend_from`'s
    /// during a soft cut), seed the read-only inputs, run `per_frame`, then
    /// the original's post-exec range checks.
    #[allow(clippy::too_many_arguments)]
    pub fn run_frame(
        &mut self,
        data: &VisData,
        levels: &Sound,
        w: usize,
        h: usize,
        time: f64,
        fps: f64,
        frame: u64,
        progress: f64,
        blend_from: Option<(&Vars, f64)>,
    ) {
        match blend_from {
            Some((old, lerp_mix)) => self.vars.reset_frame_blended(old, lerp_mix),
            None => self.vars.reset_frame(),
        }
        seed_inputs(&mut self.vars, levels, w, h, time, fps, frame, progress);
        self.vars.ctx.exec(&self.prog_frame, data);
        let gamma = self.vars.get_named("gamma").clamp(0.0, 8.0);
        self.vars.set_named("gamma", gamma);
        let echo_zoom = self.vars.get_named("echo_zoom").clamp(0.001, 1000.0);
        self.vars.set_named("echo_zoom", echo_zoom);
    }

    /// The inputs handed to this runtime's custom waves/shapes (their `q` is
    /// this runtime's post-`per_frame` state).
    #[allow(clippy::too_many_arguments)]
    pub fn frame_inputs(
        &self,
        levels: &Sound,
        time: f64,
        fps: f64,
        frame: u64,
        progress: f64,
    ) -> FrameInputs {
        FrameInputs {
            time,
            fps,
            frame: frame as f64,
            progress,
            bass: levels.bass(),
            mid: levels.mid(),
            treb: levels.treb(),
            bass_att: levels.bass_att(),
            mid_att: levels.mid_att(),
            treb_att: levels.treb_att(),
            q: std::array::from_fn(|i| self.vars.ctx.get(self.vars.q[i])),
        }
    }
}

/// Set the read-only inputs (`time`, `fps`, audio levels, geometry).
#[allow(clippy::too_many_arguments)]
fn seed_inputs(
    v: &mut Vars,
    levels: &Sound,
    w: usize,
    h: usize,
    time: f64,
    fps: f64,
    frame: u64,
    progress: f64,
) {
    v.ctx.set(v.time, time);
    v.ctx.set(v.fps, fps);
    v.ctx.set(v.frame, frame as f64);
    v.ctx.set(v.progress, progress);
    v.ctx.set(v.bass, levels.bass());
    v.ctx.set(v.mid, levels.mid());
    v.ctx.set(v.treb, levels.treb());
    v.ctx.set(v.bass_att, levels.bass_att());
    v.ctx.set(v.mid_att, levels.mid_att());
    v.ctx.set(v.treb_att, levels.treb_att());
    v.ctx.set(v.meshx, MESH_X as f64);
    v.ctx.set(v.meshy, MESH_Y as f64);
    v.ctx.set(v.pixelsx, w as f64);
    v.ctx.set(v.pixelsy, h as f64);
    let (ax, ay) = if w >= h {
        (1.0, h as f64 / w as f64)
    } else {
        (w as f64 / h as f64, 1.0)
    };
    v.ctx.set(v.aspectx, ax);
    v.ctx.set(v.aspecty, ay);
}
