//! The MilkDrop frame loop: `per_frame` equations → warp/decay feedback →
//! waveform + borders → gamma composite. Owns the two feedback framebuffers
//! and the presented output buffer (all `0x00RRGGBB`, softbuffer's format).
//!
//! Preset blending (RenderFrame / RunPerFrameEquations in the original):
//! during a soft cut both presets' per-frame equations run, the non-motion
//! variables are cosine-mixed (booleans snap at 0.5), the two warp UV meshes
//! are blended per-vertex through a random wipe/plasma/radial pattern, and
//! both presets' waves/shapes draw with crossfading alpha. The engine also
//! owns the switch timing: a randomized auto-switch clock plus the adaptive
//! loudness threshold for hard cuts (surfaced via [`MilkEngine::take_pending_cut`]
//! — the plugin does the actual load, since presets live on disk).

use vis_api::VisData;

use crate::blend::{self, BlendPattern, BlendState, Rng};
use crate::border::{self, Borders};
use crate::composite;
use crate::draw::{self, DrawList};
use crate::md2::{self, Md2Frame};
use crate::motion;
use crate::preset::MilkPreset;
use crate::runtime::PresetRuntime;
use crate::sound::Sound;
use crate::warp::{self, MESH_X, MESH_Y, UvGrid, WarpParams};
use crate::wave::{self, WaveParams};

/// `fBlendTimeAuto` — soft-cut length for timed switches.
pub const BLEND_TIME_AUTO: f64 = 2.7;
/// `fBlendTimeUser` — soft-cut length for manual next/prev/random.
pub const BLEND_TIME_USER: f64 = 1.7;
/// `fTimeBetweenPresets` + up to `fTimeBetweenPresetsRand` extra.
const TIME_BETWEEN_PRESETS: f64 = 16.0;
const TIME_BETWEEN_PRESETS_RAND: f64 = 10.0;
/// Hard-cut loudness threshold + the halflife of its post-cut decay.
const HARD_CUT_LOUDNESS_THRESH: f64 = 2.5;
const HARD_CUT_HALFLIFE: f64 = 60.0;

pub struct MilkEngine {
    w: usize,
    h: usize,
    /// Feedback source (last presented frame, pre-gamma).
    prev: Vec<u32>,
    /// Frame being built.
    next: Vec<u32>,
    /// Gamma-composited presentation copy.
    out: Vec<u32>,
    /// The active preset (`m_pState`).
    cur: PresetRuntime,
    /// The outgoing preset + blend clock/pattern during a soft cut.
    blending: Option<(PresetRuntime, BlendState)>,
    sound: Sound,
    /// Global clock — NOT reset on preset switches (like `GetTime()`).
    time: f64,
    frame_count: u64,
    /// When the active preset was loaded (drives `progress`).
    preset_start_time: f64,
    /// When the next auto-switch fires; `< 0` = recompute next frame.
    next_preset_time: f64,
    /// A cut the engine wants: `Some(blend_time)` (0 = hard cut). The plugin
    /// polls this and performs the actual load.
    pending_cut: Option<f64>,
    /// `bHardCutsDisabled` — on-beat hard cuts are off by default, like the
    /// original ships.
    pub hard_cuts_disabled: bool,
    /// The adaptive hard-cut threshold (doubles on a cut, decays back).
    hard_cut_thresh: f64,
    rng: Rng,
    /// Geometry drawn onto the pre-warp frame (motion vectors) and onto the
    /// warped frame (shapes/waves/borders), rebuilt every frame.
    pre_list: DrawList,
    post_list: DrawList,
}

impl std::fmt::Debug for MilkEngine {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MilkEngine")
            .field("w", &self.w)
            .field("h", &self.h)
            .field("frame", &self.frame_count)
            .finish_non_exhaustive()
    }
}

impl MilkEngine {
    /// New engine loaded with the built-in default preset.
    pub fn new(w: usize, h: usize) -> Self {
        let sound = Sound::default();
        let preset = crate::preset::parse(crate::seed::PRESETS[0].1);
        // The built-in preset is a compile-checked constant.
        let mut rng = Rng(0x2545_F491_4F6C_DD1D);
        let cur =
            PresetRuntime::new(preset, &sound, 0.0, &mut rng).expect("bundled preset compiles");
        Self {
            w: w.max(1),
            h: h.max(1),
            prev: vec![0; w.max(1) * h.max(1)],
            next: vec![0; w.max(1) * h.max(1)],
            out: vec![0; w.max(1) * h.max(1)],
            cur,
            blending: None,
            sound,
            time: 0.0,
            frame_count: 0,
            preset_start_time: 0.0,
            next_preset_time: -1.0,
            pending_cut: None,
            hard_cuts_disabled: true,
            hard_cut_thresh: HARD_CUT_LOUDNESS_THRESH * 2.0,
            rng,
            pre_list: DrawList::new(),
            post_list: DrawList::new(),
        }
    }

    pub fn resize(&mut self, w: usize, h: usize) {
        self.w = w.max(1);
        self.h = h.max(1);
        let n = self.w * self.h;
        self.prev = vec![0; n];
        self.next = vec![0; n];
        self.out = vec![0; n];
    }

    /// Perturb the switch-timing/blend-pattern RNG (deterministic by default).
    pub fn seed_rng(&mut self, seed: u64) {
        self.rng.0 ^= seed | 1;
    }

    /// The cut the engine wants this frame, if any: `Some(blend_time)`,
    /// 0.0 meaning a hard cut. Consumed by the caller, who loads a random
    /// preset via [`set_preset_blended`](Self::set_preset_blended).
    pub fn take_pending_cut(&mut self) -> Option<f64> {
        self.pending_cut.take()
    }

    /// Load a parsed preset instantly (no blend). On a compile error the
    /// previous preset stays active.
    pub fn set_preset(&mut self, preset: MilkPreset) -> Result<(), String> {
        self.set_preset_blended(preset, 0.0)
    }

    /// Load a parsed preset, soft-cutting from the current one over
    /// `blend_time` seconds (0 = instant). On a compile error the previous
    /// preset stays active and no blend starts.
    pub fn set_preset_blended(
        &mut self,
        preset: MilkPreset,
        blend_time: f64,
    ) -> Result<(), String> {
        let new_rt = PresetRuntime::new(preset, &self.sound, self.time, &mut self.rng)?;
        let old_rt = std::mem::replace(&mut self.cur, new_rt);
        if blend_time >= 0.001 {
            let (aspx, aspy) = aspect(self.w, self.h);
            self.blending = Some((
                old_rt,
                BlendState {
                    start_time: self.time,
                    duration: blend_time,
                    progress: 0.0,
                    pattern: BlendPattern::randomize(&mut self.rng, aspx, aspy),
                },
            ));
        } else {
            self.blending = None;
        }
        self.preset_start_time = self.time;
        self.next_preset_time = -1.0; // recompute at the top of the next frame
        Ok(())
    }

    /// Advance the switch clocks and the blend progress; queue auto/hard
    /// cuts (the top of the original's RenderFrame).
    fn update_timers(&mut self, fps: f64) {
        if self.next_preset_time < 0.0 {
            let dt = TIME_BETWEEN_PRESETS_RAND * (self.rng.next_u64() % 1000) as f64 * 0.001;
            self.next_preset_time = self.time + BLEND_TIME_AUTO + TIME_BETWEEN_PRESETS + dt;
        }
        if self.next_preset_time < self.time && self.pending_cut.is_none() {
            self.pending_cut = Some(BLEND_TIME_AUTO);
        }

        if let Some((_, b)) = &mut self.blending {
            b.progress = (self.time - b.start_time) / b.duration;
            if b.progress > 1.0 {
                self.blending = None;
            }
        }

        // Hard cuts: fire when the summed relative loudness spikes past an
        // adaptive threshold, which doubles on a cut and decays back to the
        // base with a halflife (the exact constants of the original).
        if fps > 1.0 && !self.hard_cuts_disabled {
            let loud = self.sound.bass() + self.sound.mid() + self.sound.treb();
            if loud > self.hard_cut_thresh * 3.0 {
                if self.pending_cut.is_none() {
                    self.pending_cut = Some(0.0);
                }
                self.hard_cut_thresh *= 2.0;
            } else {
                let k = -1.3863 / (HARD_CUT_HALFLIFE * fps);
                self.hard_cut_thresh = (self.hard_cut_thresh - HARD_CUT_LOUDNESS_THRESH) * k.exp()
                    + HARD_CUT_LOUDNESS_THRESH;
            }
        }
    }

    /// `CBlendableFloat::eval(GetTime())` for a preset scalar: ramps linearly
    /// from the old preset's value over the blend duration.
    fn blended_scalar(&self, key: &str, default: f64) -> f64 {
        let val = self.cur.preset.get(key, default);
        match &self.blending {
            Some((old, b)) => {
                let mix = b.progress.clamp(0.0, 1.0);
                old.preset.get(key, default) * (1.0 - mix) + val * mix
            }
            None => val,
        }
    }

    /// Render one frame on the CPU backend; returns the presented pixels
    /// (`w*h`, `0x00RRGGBB`).
    pub fn render(&mut self, data: &VisData, dt: f64) -> &[u32] {
        let plan = self.plan(data, dt);
        self.execute_cpu(&plan);
        &self.out
    }

    /// The geometry lists built by the latest [`plan`](Self::plan): drawn
    /// onto the pre-warp frame (motion vectors) and the warped frame
    /// (shapes/waves/borders) respectively.
    pub fn lists(&self) -> (&DrawList, &DrawList) {
        (&self.pre_list, &self.post_list)
    }

    /// Advance one frame — sound analysis, timers, per-frame equations, the
    /// warp mesh, and the geometry draw lists — without rasterizing
    /// anything. The returned plan plus [`lists`](Self::lists) is everything
    /// a backend needs to draw the frame.
    pub fn plan(&mut self, data: &VisData, dt: f64) -> FramePlan {
        let dt = dt.clamp(1.0 / 1000.0, 0.1);
        self.time += dt;
        self.frame_count += 1;
        let fps = 1.0 / dt;
        self.sound.update(data, fps);
        self.update_timers(fps);

        // `progress` runs 0..1 from the preset load to the scheduled switch.
        let progress = (self.time - self.preset_start_time)
            / (self.next_preset_time - self.preset_start_time).max(1e-9);

        // Per-frame equations — both presets' while blending, then the
        // non-motion variables are mixed into `cur` (RunPerFrameEquations).
        let (w, h, time, frame) = (self.w, self.h, self.time, self.frame_count);
        match &mut self.blending {
            Some((old_rt, b)) => {
                let lerp = b.progress.clamp(0.0, 1.0);
                self.cur.run_frame(
                    data,
                    &self.sound,
                    w,
                    h,
                    time,
                    fps,
                    frame,
                    progress,
                    Some((&old_rt.vars, lerp)),
                );
                old_rt.run_frame(data, &self.sound, w, h, time, fps, frame, progress, None);
                blend::mix_vars(&mut self.cur.vars, &old_rt.vars, b.progress);
            }
            None => {
                self.cur
                    .run_frame(data, &self.sound, w, h, time, fps, frame, progress, None);
            }
        }

        // Warp the previous frame into the next one. During a blend both
        // presets' meshes are computed (each through its own per-pixel code)
        // and mixed per-vertex by the blend pattern; the ripple clock and
        // warp scale come from the incoming preset for both, like the
        // original's ComputeGridAlphaValues.
        let wp = WarpParams {
            anim_speed: self.cur.preset.get("fwarpanimspeed", 1.0),
            scale: self.blended_scalar("fwarpscale", 1.0),
            time: self.time,
            decay: self.cur.vars.get_named("decay"),
            wrap: self.cur.vars.get_named("wrap") > 0.0,
        };
        let mut uvs = warp::compute_uvs(
            self.w,
            self.h,
            &mut self.cur.vars,
            &self.cur.prog_pixel,
            data,
            &wp,
        );
        if let Some((old_rt, b)) = &mut self.blending {
            let old_uvs = warp::compute_uvs(
                self.w,
                self.h,
                &mut old_rt.vars,
                &old_rt.prog_pixel,
                data,
                &wp,
            );
            for gy in 0..=MESH_Y {
                for gx in 0..=MESH_X {
                    let mix2 = b.pattern.mix_at(gx, gy, b.progress) as f32;
                    let n = &mut uvs[gy][gx];
                    let o = old_uvs[gy][gx];
                    n.0 = n.0 * mix2 + o.0 * (1.0 - mix2);
                    n.1 = n.1 * mix2 + o.1 * (1.0 - mix2);
                }
            }
        }
        let vars = &self.cur.vars;
        self.pre_list.clear();
        motion::draw(
            &mut self.pre_list,
            self.w,
            self.h,
            &uvs,
            &motion::MvParams {
                x: vars.get_named("mv_x"),
                y: vars.get_named("mv_y"),
                dx: vars.get_named("mv_dx"),
                dy: vars.get_named("mv_dy"),
                l: vars.get_named("mv_l"),
                r: vars.get_named("mv_r"),
                g: vars.get_named("mv_g"),
                b: vars.get_named("mv_b"),
                a: vars.get_named("mv_a"),
            },
        );
        self.post_list.clear();

        // Custom shapes first, then custom waves (the original draws shapes
        // first so the waves land on top). While blending, both presets'
        // draw — the incoming at `progress` alpha, the outgoing at `1-progress`.
        let wave_scale = self.blended_scalar("fwavescale", 1.0);
        let cur_inputs =
            self.cur
                .frame_inputs(&self.sound, self.time, fps, self.frame_count, progress);
        // Incoming preset draws at `progress` alpha, outgoing at `1-progress`.
        let alpha_new = self.blending.as_ref().map_or(1.0, |(_, b)| b.progress);
        for s in &mut self.cur.custom_shapes {
            s.draw(
                &mut self.post_list,
                self.w,
                self.h,
                data,
                &cur_inputs,
                alpha_new,
            );
        }
        if let Some((old_rt, b)) = &mut self.blending {
            let alpha_old = 1.0 - b.progress;
            let old_inputs =
                old_rt.frame_inputs(&self.sound, self.time, fps, self.frame_count, progress);
            for s in &mut old_rt.custom_shapes {
                s.draw(
                    &mut self.post_list,
                    self.w,
                    self.h,
                    data,
                    &old_inputs,
                    alpha_old,
                );
            }
        }
        for cw in &mut self.cur.custom_waves {
            cw.draw(
                &mut self.post_list,
                self.w,
                self.h,
                data,
                &self.sound,
                &cur_inputs,
                wave_scale,
                alpha_new,
            );
        }
        if let Some((old_rt, b)) = &mut self.blending {
            let alpha_old = 1.0 - b.progress;
            let old_inputs =
                old_rt.frame_inputs(&self.sound, self.time, fps, self.frame_count, progress);
            let old_scale = old_rt.preset.get("fwavescale", 1.0);
            for cw in &mut old_rt.custom_waves {
                cw.draw(
                    &mut self.post_list,
                    self.w,
                    self.h,
                    data,
                    &self.sound,
                    &old_inputs,
                    old_scale,
                    alpha_old,
                );
            }
        }

        // Waveform + borders on top. If the old preset's (static) wave mode
        // differs, both are built and geometrically blended.
        let vars = &self.cur.vars;
        let wave_p = WaveParams {
            mode: vars.get_named("wave_mode") as i32,
            x: vars.get_named("wave_x"),
            y: vars.get_named("wave_y"),
            r: vars.get_named("wave_r"),
            g: vars.get_named("wave_g"),
            b: vars.get_named("wave_b"),
            a: vars.get_named("wave_a"),
            mystery: vars.get_named("wave_mystery"),
            dots: vars.get_named("wave_usedots") > 0.0,
            thick: vars.get_named("wave_thick") > 0.0,
            additive: vars.get_named("wave_additive") > 0.0,
            brighten: vars.get_named("wave_brighten") > 0.0,
            scale: wave_scale,
            smoothing: self.blended_scalar("fwavesmoothing", 0.75),
            mod_alpha: self.cur.preset.get("bmodwavealphabyvolume", 0.0) > 0.0,
            mod_start: self.blended_scalar("fmodwavealphastart", 0.75),
            mod_end: self.blended_scalar("fmodwavealphaend", 0.95),
            time: self.time,
            imm_rel: [self.sound.bass(), self.sound.mid(), self.sound.treb()],
            blending: self.blending.is_some(),
        };
        let old_wave = self
            .blending
            .as_ref()
            .map(|(old_rt, b)| (old_rt.wave_mode, b.progress));
        wave::draw(&mut self.post_list, self.w, self.h, data, &wave_p, old_wave);
        // darken_center + borders live in the same draw stage (DrawSprites).
        let vars = &self.cur.vars;
        if vars.get_named("darken_center") > 0.0 {
            border::draw_darken_center(&mut self.post_list);
        }
        border::draw_borders(
            &mut self.post_list,
            self.w,
            self.h,
            &Borders {
                ob_size: vars.get_named("ob_size"),
                ob_rgba: (
                    vars.get_named("ob_r"),
                    vars.get_named("ob_g"),
                    vars.get_named("ob_b"),
                    vars.get_named("ob_a"),
                ),
                ib_size: vars.get_named("ib_size"),
                ib_rgba: (
                    vars.get_named("ib_r"),
                    vars.get_named("ib_g"),
                    vars.get_named("ib_b"),
                    vars.get_named("ib_a"),
                ),
            },
        );

        // Final composite (ShowToUser): video echo + gamma + post filters.
        // The un-echoed, un-gamma'd frame is what feeds back. When the two
        // presets' echo orientations differ, the echo fades out then back in
        // with the new orientation (the original's crossfade special case).
        let mut echo_alpha = vars.get_named("echo_alpha");
        let mut echo_orient = vars.get_named("echo_orient") as i32;
        if let Some((old_rt, b)) = &self.blending
            && self.blended_scalar("fvideoechoalpha", 0.0) > 0.01
            && old_rt.echo_alpha_default > 0.01
            && self.cur.echo_orient != old_rt.echo_orient
        {
            let cosm = blend::cosine_interp(b.progress);
            if b.progress < 0.5 {
                echo_orient = old_rt.echo_orient;
                echo_alpha *= 1.0 - 2.0 * cosm;
            } else {
                echo_alpha *= 2.0 * cosm - 1.0;
            }
        }
        let cp = composite::Params {
            gamma: vars.get_named("gamma").clamp(0.0, 8.0),
            echo_alpha,
            echo_zoom: vars.get_named("echo_zoom"),
            echo_orient,
            brighten: vars.get_named("brighten") > 0.0,
            darken: vars.get_named("darken") > 0.0,
            solarize: vars.get_named("solarize") > 0.0,
            invert: vars.get_named("invert") > 0.0,
            shader: self.blended_scalar("fshader", 0.0),
            time: self.time,
        };
        // MilkDrop 2 shader inputs (GPU backends only; MD1 presets carry
        // generated default shaders, so every preset has them). During a
        // soft cut the outgoing preset gets its own frame and the GPU
        // backend runs both presets' shaders through the blend pattern's
        // per-vertex alphas (the original's WarpedBlit/ShowToUser passes).
        let md2 = build_md2_frame(
            &self.cur,
            &self.sound,
            &mut self.rng,
            self.time,
            fps,
            self.frame_count,
            progress,
        );
        let (md2_old, blend_alphas) = match &self.blending {
            Some((old_rt, b)) => {
                let f = build_md2_frame(
                    old_rt,
                    &self.sound,
                    &mut self.rng,
                    self.time,
                    fps,
                    self.frame_count,
                    progress,
                );
                let mut a = Box::new([[0f32; MESH_X + 1]; MESH_Y + 1]);
                for (gy, row) in a.iter_mut().enumerate() {
                    for (gx, m) in row.iter_mut().enumerate() {
                        *m = b.pattern.mix_at(gx, gy, b.progress) as f32;
                    }
                }
                (Some(f), Some(a))
            }
            None => (None, None),
        };

        FramePlan {
            uvs,
            warp: wp,
            comp: cp,
            md2: Some(md2),
            md2_old,
            blend_alphas,
        }
    }

    /// Execute a plan on the software backend: rasterize the geometry lists,
    /// warp, composite into `out`, and advance the feedback swap.
    pub fn execute_cpu(&mut self, plan: &FramePlan) {
        draw::render_cpu(&mut self.prev, self.w, self.h, &self.pre_list);
        warp::rasterize(
            &self.prev,
            &mut self.next,
            self.w,
            self.h,
            &plan.uvs,
            &plan.warp,
        );
        draw::render_cpu(&mut self.next, self.w, self.h, &self.post_list);
        composite::run(&self.next, &mut self.out, self.w, self.h, &plan.comp);
        std::mem::swap(&mut self.prev, &mut self.next);
    }
}

/// One planned frame: the blended warp-mesh UVs plus the warp and composite
/// parameters. The geometry lives in the engine ([`MilkEngine::lists`]).
#[derive(Debug)]
pub struct FramePlan {
    pub uvs: Box<UvGrid>,
    pub warp: WarpParams,
    pub comp: composite::Params,
    /// MilkDrop 2 shader inputs (ignored by the CPU backend).
    pub md2: Option<Md2Frame>,
    /// The outgoing preset's shader inputs while soft-cutting — the GPU
    /// backend runs its warp/comp as pass 0 under the incoming preset's
    /// alpha-blended pass 1.
    pub md2_old: Option<Md2Frame>,
    /// Blend-pattern alphas per warp-mesh vertex (1 = fully the incoming
    /// preset), `Some` only while soft-cutting.
    pub blend_alphas: Option<Box<[[f32; MESH_X + 1]; MESH_Y + 1]>>,
}

/// The per-preset shader inputs `ApplyShaderParams` uploads each frame —
/// built from one runtime's own post-`per_frame` variables (during a blend
/// each preset gets its own frame, like the original's per-state call).
fn build_md2_frame(
    rt: &PresetRuntime,
    sound: &Sound,
    rng: &mut Rng,
    time: f64,
    fps: f64,
    frame_count: u64,
    progress: f64,
) -> Md2Frame {
    let vars = &rt.vars;
    let raw_min = [
        vars.get_named("blur1_min") as f32,
        vars.get_named("blur2_min") as f32,
        vars.get_named("blur3_min") as f32,
    ];
    let raw_max = [
        vars.get_named("blur1_max") as f32,
        vars.get_named("blur2_max") as f32,
        vars.get_named("blur3_max") as f32,
    ];
    let (blur_min, blur_max) = md2::safe_blur_min_max(raw_min, raw_max);
    let mut q = [0f32; 32];
    for (i, qv) in q.iter_mut().enumerate() {
        *qv = vars.ctx.get(vars.q[i]) as f32;
    }
    let rot = md2::rot_matrices(&rt.md2, time as f32, rng);
    let mut frand = || (rng.frand()) as f32;
    let t_preset = time - rt.start_time;
    Md2Frame {
        preset: rt.md2.clone(),
        q,
        blur_min,
        blur_max,
        edge_darken: vars.get_named("blur1_edge_darken") as f32,
        rand_frame: [frand(), frand(), frand(), frand()],
        time_wrapped: (t_preset - (t_preset / 10000.0).floor() * 10000.0) as f32,
        time_global: time as f32,
        fps: fps as f32,
        frame: frame_count as f32,
        progress: progress as f32,
        imm_rel: [sound.bass() as f32, sound.mid() as f32, sound.treb() as f32],
        avg_rel: [
            sound.bass_att() as f32,
            sound.mid_att() as f32,
            sound.treb_att() as f32,
        ],
        rot,
    }
}

/// Aspect factors from the framebuffer size — the long axis gets 1.0.
fn aspect(w: usize, h: usize) -> (f64, f64) {
    if w >= h {
        (1.0, h as f64 / w as f64)
    } else {
        (w as f64 / h as f64, 1.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn loud_data() -> VisData {
        let mut d = VisData::default();
        for i in 0..vis_api::VIS_POINTS {
            let s = (i as f64 * 0.15).sin();
            d.waveform[0][i] = (128.0 + s * 90.0) as u8;
            d.waveform[1][i] = (128.0 - s * 90.0) as u8;
        }
        d
    }

    #[test]
    fn default_preset_lights_pixels_and_feeds_back() {
        let mut e = MilkEngine::new(96, 72);
        let d = loud_data();
        let first_lit = e.render(&d, 1.0 / 60.0).iter().filter(|&&p| p != 0).count();
        assert!(first_lit > 0, "wave should draw something");
        // Silence next: the warped feedback of the previous wave must survive.
        let silent = VisData::default();
        let lit = e
            .render(&silent, 1.0 / 60.0)
            .iter()
            .filter(|&&p| p != 0)
            .count();
        assert!(lit > 0, "decay feedback should keep pixels lit");
    }

    #[test]
    fn per_frame_init_seeds_q_vars() {
        let mut e = MilkEngine::new(16, 16);
        let p =
            crate::preset::parse("per_frame_init_1=q1=0.25\nper_frame_1=zoom=q1+1;\nzoom=1.0\n");
        e.set_preset(p).unwrap();
        assert_eq!(e.cur.vars.q_init[0], 0.25);
    }

    #[test]
    fn custom_shape_draws_and_reads_q() {
        // A shape whose per-frame code depends on q1 (set in the preset's
        // init): 4 instances of a solid octagon centered on screen. Even on
        // a silent frame it must light pixels over a black framebuffer.
        let mut e = MilkEngine::new(64, 48);
        let p = crate::preset::parse(
            "fdecay=1.0\n\
             per_frame_init_1=q1=0.3;\n\
             shapecode_0_enabled=1\n\
             shapecode_0_sides=8\n\
             shapecode_0_a=1\n\
             shapecode_0_a2=1\n\
             shape_0_per_frame1=rad=q1;\n",
        );
        e.set_preset(p).unwrap();
        let out = e.render(&VisData::default(), 1.0 / 60.0);
        let lit = out.iter().filter(|&&px| px != 0).count();
        assert!(lit > 50, "shape should fill pixels, lit={lit}");
    }

    #[test]
    fn custom_wave_per_point_code_moves_points() {
        let mut e = MilkEngine::new(64, 48);
        // Wave locked to a horizontal line at y=0.25 with full alpha; the
        // per-point code overrides x/y entirely, so even silence draws it.
        let p = crate::preset::parse(
            "fdecay=1.0\n\
             fwavealpha=0\n\
             wavecode_0_enabled=1\n\
             wavecode_0_samples=64\n\
             wavecode_0_a=1\n\
             wave_0_per_point1=x=sample; y=0.25;\n",
        );
        e.set_preset(p).unwrap();
        let out = e.render(&loud_data(), 1.0 / 60.0);
        // y=0.25 is aspect-scaled like the original: ndc_y = (1-2·0.25)/0.75,
        // and NDC y=-1 is the top, so the line lands on row (1+ndc_y)/2·48
        // = 40 — i.e. y=0.25 sits near the BOTTOM (custom-wave y: 1=top).
        let row = 40usize;
        let lit_row = out[row * 64..(row + 1) * 64]
            .iter()
            .filter(|&&px| px != 0)
            .count();
        assert!(lit_row > 30, "wave line should span the row, lit={lit_row}");
    }

    #[test]
    fn wave_init_t_values_reseed_each_frame() {
        let mut e = MilkEngine::new(16, 16);
        let p = crate::preset::parse(
            "wavecode_0_enabled=1\n\
             wavecode_0_samples=4\n\
             wave_0_init1=t1=0.75;\n\
             wave_0_per_frame1=a=t1; t1=0;\n",
        );
        e.set_preset(p).unwrap();
        let d = VisData::default();
        e.render(&d, 1.0 / 60.0);
        e.render(&d, 1.0 / 60.0);
        // `a=t1` must see the init value on the second frame too — the
        // per-frame `t1=0` write is undone by the top-of-frame reseed.
        assert_eq!(e.cur.custom_waves[0].var_for_tests("a"), 0.75);
    }

    #[test]
    fn all_wave_modes_draw() {
        // Every mode 0..7 must light pixels on a loud frame (mode 8 doesn't
        // exist: the original takes wave_mode % 8).
        let d = loud_data();
        for mode in 0..8 {
            let mut e = MilkEngine::new(64, 48);
            let p = crate::preset::parse(&format!("fdecay=1.0\nnwavemode={mode}\nfwavealpha=1\n"));
            e.set_preset(p).unwrap();
            let lit = e
                .render(&d, 1.0 / 60.0)
                .iter()
                .filter(|&&px| px != 0)
                .count();
            assert!(lit > 0, "wave mode {mode} drew nothing");
        }
    }

    #[test]
    fn all_bundled_presets_load_and_render() {
        let mut e = MilkEngine::new(64, 48);
        let d = loud_data();
        for (name, body) in crate::seed::PRESETS {
            let p = crate::preset::parse(body);
            e.set_preset(p)
                .unwrap_or_else(|err| panic!("{name}: {err}"));
            let lit = e
                .render(&d, 1.0 / 60.0)
                .iter()
                .filter(|&&px| px != 0)
                .count();
            assert!(lit > 0, "{name}: first frame should light pixels");
        }
    }

    #[test]
    fn bad_preset_keeps_previous() {
        let mut e = MilkEngine::new(16, 16);
        let before = e.cur.preset.clone();
        let bad = crate::preset::parse("per_frame_1=zoom=(;\n");
        assert!(e.set_preset(bad).is_err());
        assert_eq!(
            e.cur.preset.scalars.len(),
            before.scalars.len(),
            "failed load must not replace the active preset"
        );
    }

    #[test]
    fn blended_load_crossfades_then_finishes() {
        let mut e = MilkEngine::new(64, 48);
        let d = loud_data();
        e.render(&d, 1.0 / 60.0);
        // Blend to a visually distinct preset over 0.5s.
        let b = crate::preset::parse("fdecay=0.5\nnwavemode=5\nfwavealpha=1\n");
        e.set_preset_blended(b, 0.5).unwrap();
        assert!(e.blending.is_some(), "soft cut should start a blend");
        // Mid-blend frames must still render and light pixels.
        for _ in 0..10 {
            let lit = e.render(&d, 1.0 / 60.0).iter().filter(|&&p| p != 0).count();
            assert!(lit > 0, "mid-blend frame went black");
        }
        assert!(e.blending.is_some(), "10/30 frames in, still blending");
        for _ in 0..25 {
            e.render(&d, 1.0 / 60.0);
        }
        assert!(e.blending.is_none(), "blend must end after its duration");
        assert_eq!(e.cur.preset.get("nwavemode", 0.0), 5.0);
    }

    #[test]
    fn blend_plan_carries_both_presets_shader_frames() {
        let mut e = MilkEngine::new(32, 24);
        let d = loud_data();
        e.render(&d, 1.0 / 60.0);
        let first_id = e.cur.md2.id;
        e.set_preset_blended(crate::preset::parse("fdecay=0.5\n"), 1.0)
            .unwrap();
        let plan = e.plan(&d, 1.0 / 60.0);
        let old = plan.md2_old.expect("outgoing preset's shader frame");
        assert_eq!(old.preset.id, first_id);
        assert_ne!(plan.md2.as_ref().unwrap().preset.id, first_id);
        let alphas = plan.blend_alphas.expect("blend-pattern alphas");
        // One frame into a 1s blend: the incoming preset is barely visible.
        assert!(
            alphas.iter().flatten().all(|a| (0.0..=1.0).contains(a)),
            "alphas in range"
        );
        assert!(alphas.iter().flatten().sum::<f32>() < 0.5 * alphas.len() as f32);
        // After the blend, the plan is single-preset again.
        for _ in 0..70 {
            e.plan(&d, 1.0 / 60.0);
        }
        let plan = e.plan(&d, 1.0 / 60.0);
        assert!(plan.md2_old.is_none() && plan.blend_alphas.is_none());
    }

    #[test]
    fn hard_load_does_not_blend() {
        let mut e = MilkEngine::new(16, 16);
        e.render(&loud_data(), 1.0 / 60.0);
        let b = crate::preset::parse("fdecay=0.5\n");
        e.set_preset_blended(b, 0.0).unwrap();
        assert!(e.blending.is_none());
    }

    #[test]
    fn auto_switch_requests_a_soft_cut() {
        let mut e = MilkEngine::new(16, 16);
        let d = VisData::default();
        // Auto-switch fires between 18.7s and 28.7s; 0.1s frames get there.
        let mut cut = None;
        for _ in 0..300 {
            e.render(&d, 0.1);
            if let Some(bt) = e.take_pending_cut() {
                cut = Some(bt);
                break;
            }
        }
        assert_eq!(
            cut,
            Some(BLEND_TIME_AUTO),
            "timed switch should be a soft cut"
        );
        // Loading the next preset reschedules — no immediate re-request.
        e.set_preset_blended(crate::preset::parse("fdecay=0.9\n"), BLEND_TIME_AUTO)
            .unwrap();
        e.render(&d, 0.1);
        assert_eq!(e.take_pending_cut(), None);
    }

    #[test]
    fn hard_cut_fires_on_loudness_spike() {
        let mut e = MilkEngine::new(16, 16);
        e.hard_cuts_disabled = false;
        // Settle the long-running average on silence, then spike.
        let silent = VisData::default();
        for _ in 0..60 {
            e.render(&silent, 1.0 / 60.0);
            e.take_pending_cut();
        }
        // A loud tone: after a silent long-average, the first analyzed frame
        // sends the relative band levels far past the threshold.
        let d = loud_data();
        let mut fired = None;
        for _ in 0..5 {
            e.render(&d, 1.0 / 60.0);
            if let Some(bt) = e.take_pending_cut() {
                fired = Some(bt);
                break;
            }
        }
        assert_eq!(fired, Some(0.0), "loudness spike should request a hard cut");
    }

    #[test]
    fn progress_tracks_the_switch_clock() {
        let mut e = MilkEngine::new(16, 16);
        // Surface `progress` through the script-visible `monitor` var.
        e.set_preset(crate::preset::parse("per_frame_1=monitor=progress;\n"))
            .unwrap();
        let d = VisData::default();
        e.render(&d, 0.1);
        let p1 = e.cur.vars.get_named("monitor");
        for _ in 0..50 {
            e.render(&d, 0.1);
        }
        let p2 = e.cur.vars.get_named("monitor");
        assert!(p1 > 0.0 && p1 < 0.05, "progress starts near 0, got {p1}");
        assert!(
            p2 > p1,
            "progress must grow toward the switch ({p1} → {p2})"
        );
        assert!(p2 < 1.0, "5.1s into a ≥18.7s window, got {p2}");
    }
}
