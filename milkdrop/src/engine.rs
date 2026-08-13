//! The MilkDrop frame loop: `per_frame` equations → warp/decay feedback →
//! waveform + borders → gamma composite. Owns the two feedback framebuffers
//! and the presented output buffer (all `0x00RRGGBB`, softbuffer's format).

use eel::Program;
use vis_api::VisData;

use crate::composite;
use crate::custom_shape::CustomShape;
use crate::custom_wave::CustomWave;
use crate::motion;
use crate::preset::MilkPreset;
use crate::vars::{AudioLevels, FrameInputs, Vars};
use crate::warp::{self, MESH_X, MESH_Y, WarpParams};
use crate::wave::{self, Borders, WaveParams};

pub struct MilkEngine {
    w: usize,
    h: usize,
    /// Feedback source (last presented frame, pre-gamma).
    prev: Vec<u32>,
    /// Frame being built.
    next: Vec<u32>,
    /// Gamma-composited presentation copy.
    out: Vec<u32>,
    vars: Vars,
    preset: MilkPreset,
    prog_frame: Program,
    prog_pixel: Program,
    /// Enabled `wavecode_N` / `shapecode_N` blocks, each with its own EEL
    /// context (built at preset load).
    custom_waves: Vec<CustomWave>,
    custom_shapes: Vec<CustomShape>,
    levels: AudioLevels,
    /// Seconds since the preset loaded (drives `time` and the warp clock).
    time: f64,
    frame_count: u64,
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
        let preset = crate::preset::parse(crate::seed::PRESETS[0].1);
        let mut vars = Vars::new(&MilkPreset::default());
        let empty = vars.ctx.compile("").expect("empty program compiles");
        let mut e = Self {
            w: w.max(1),
            h: h.max(1),
            prev: vec![0; w.max(1) * h.max(1)],
            next: vec![0; w.max(1) * h.max(1)],
            out: vec![0; w.max(1) * h.max(1)],
            vars,
            preset: MilkPreset::default(),
            prog_frame: empty.clone(),
            prog_pixel: empty,
            custom_waves: Vec::new(),
            custom_shapes: Vec::new(),
            levels: AudioLevels::default(),
            time: 0.0,
            frame_count: 0,
        };
        // The built-in preset is a compile-checked constant.
        e.set_preset(preset).expect("bundled preset compiles");
        e
    }

    pub fn resize(&mut self, w: usize, h: usize) {
        self.w = w.max(1);
        self.h = h.max(1);
        let n = self.w * self.h;
        self.prev = vec![0; n];
        self.next = vec![0; n];
        self.out = vec![0; n];
    }

    /// Load a parsed preset: fresh variable state, compile the three blocks,
    /// run `per_frame_init`, capture `q1..q8`. On a compile error the previous
    /// preset stays active.
    pub fn set_preset(&mut self, preset: MilkPreset) -> Result<(), String> {
        let mut vars = Vars::new(&preset);
        let prog_init = vars.ctx.compile(&preset.per_frame_init)?;
        let prog_frame = vars.ctx.compile(&preset.per_frame)?;
        let prog_pixel = vars.ctx.compile(&preset.per_pixel)?;

        vars.reset_frame();
        seed_inputs(&mut vars, &self.levels, self.w, self.h, 0.0, 60.0, 0);
        vars.ctx.exec(&prog_init, &VisData::default());
        vars.capture_q_init();

        // Custom waves/shapes: their init code runs now (like the original's
        // RecompileExpressions at load), seeing the post-init q values.
        let load_inputs = FrameInputs {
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
        self.custom_waves = preset
            .waves
            .iter()
            .filter(|c| c.enabled)
            .map(|c| CustomWave::new(c, &load_inputs))
            .collect();
        self.custom_shapes = preset
            .shapes
            .iter()
            .filter(|c| c.enabled)
            .map(|c| CustomShape::new(c, &load_inputs))
            .collect();

        self.vars = vars;
        self.preset = preset;
        self.prog_frame = prog_frame;
        self.prog_pixel = prog_pixel;
        self.time = 0.0;
        self.frame_count = 0;
        Ok(())
    }

    /// Render one frame; returns the presented pixels (`w*h`, `0x00RRGGBB`).
    pub fn render(&mut self, data: &VisData, dt: f64) -> &[u32] {
        let dt = dt.clamp(1.0 / 1000.0, 0.1);
        self.time += dt;
        self.frame_count += 1;
        self.levels.update(data);

        // Top of frame: preset defaults + q init values, then inputs, then the
        // per-frame equations.
        let vars = &mut self.vars;
        vars.reset_frame();
        seed_inputs(
            vars,
            &self.levels,
            self.w,
            self.h,
            self.time,
            1.0 / dt,
            self.frame_count,
        );
        vars.ctx.exec(&self.prog_frame, data);

        // Warp the previous frame into the next one. The UV mesh is computed
        // first so the motion vectors can be stamped onto the pre-warp frame
        // (the original draws them to VS0 before the warped blit) and get
        // dragged into the feedback this same frame.
        let wp = WarpParams {
            anim_speed: self.preset.get("fwarpanimspeed", 1.0),
            scale: self.preset.get("fwarpscale", 1.0),
            time: self.time,
            decay: vars.get_named("decay"),
            wrap: vars.get_named("wrap") > 0.0,
        };
        let uvs = warp::compute_uvs(self.w, self.h, vars, &self.prog_pixel, data, &wp);
        motion::draw(
            &mut self.prev,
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
        warp::rasterize(&self.prev, &mut self.next, self.w, self.h, &uvs, &wp);

        // Custom shapes first, then custom waves (the original draws shapes
        // first so the waves land on top), then the basic wave + borders.
        let inputs = FrameInputs {
            time: self.time,
            fps: 1.0 / dt,
            frame: self.frame_count as f64,
            progress: (self.time / 30.0).clamp(0.0, 1.0),
            bass: self.levels.bass(),
            mid: self.levels.mid(),
            treb: self.levels.treb(),
            bass_att: self.levels.bass_att(),
            mid_att: self.levels.mid_att(),
            treb_att: self.levels.treb_att(),
            q: std::array::from_fn(|i| self.vars.ctx.get(self.vars.q[i])),
        };
        for s in &mut self.custom_shapes {
            s.draw(&mut self.next, self.w, self.h, data, &inputs);
        }
        let wave_scale = self.preset.get("fwavescale", 1.0);
        for cw in &mut self.custom_waves {
            cw.draw(&mut self.next, self.w, self.h, data, &inputs, wave_scale);
        }

        // Waveform + borders on top.
        let vars = &mut self.vars;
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
            smoothing: self.preset.get("fwavesmoothing", 0.75),
            mod_alpha: self.preset.get("bmodwavealphabyvolume", 0.0) > 0.0,
            mod_start: self.preset.get("fmodwavealphastart", 0.75),
            mod_end: self.preset.get("fmodwavealphaend", 0.95),
            time: self.time,
            imm_rel: [self.levels.bass(), self.levels.mid(), self.levels.treb()],
        };
        wave::draw(&mut self.next, self.w, self.h, data, &wave_p);
        // darken_center + borders live in the same draw stage (DrawSprites).
        if vars.get_named("darken_center") > 0.0 {
            wave::draw_darken_center(&mut self.next, self.w, self.h);
        }
        wave::draw_borders(
            &mut self.next,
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
        // The un-echoed, un-gamma'd frame is what feeds back.
        let cp = composite::Params {
            gamma: vars.get_named("gamma").clamp(0.0, 8.0),
            echo_alpha: vars.get_named("echo_alpha"),
            echo_zoom: vars.get_named("echo_zoom"),
            echo_orient: vars.get_named("echo_orient") as i32,
            brighten: vars.get_named("brighten") > 0.0,
            darken: vars.get_named("darken") > 0.0,
            solarize: vars.get_named("solarize") > 0.0,
            invert: vars.get_named("invert") > 0.0,
            shader: self.preset.get("fshader", 0.0),
            time: self.time,
        };
        composite::run(&self.next, &mut self.out, self.w, self.h, &cp);

        std::mem::swap(&mut self.prev, &mut self.next);
        &self.out
    }
}

/// Set the read-only inputs (`time`, `fps`, audio levels, geometry).
fn seed_inputs(
    v: &mut Vars,
    levels: &AudioLevels,
    w: usize,
    h: usize,
    time: f64,
    fps: f64,
    frame: u64,
) {
    v.ctx.set(v.time, time);
    v.ctx.set(v.fps, fps);
    v.ctx.set(v.frame, frame as f64);
    // MilkDrop's progress runs 0..1 over the time-between-presets; wac
    // doesn't auto-switch yet, so approximate against a 30s horizon.
    v.ctx.set(v.progress, (time / 30.0).clamp(0.0, 1.0));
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

#[cfg(test)]
mod tests {
    use super::*;

    fn loud_data() -> VisData {
        let mut d = VisData::default();
        for i in 0..vis_api::VIS_POINTS {
            let s = (i as f64 * 0.15).sin();
            d.waveform[0][i] = (128.0 + s * 90.0) as u8;
            d.waveform[1][i] = (128.0 - s * 90.0) as u8;
            d.spectrum[0][i] = 120;
            d.spectrum[1][i] = 120;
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
        assert_eq!(e.vars.q_init[0], 0.25);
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
        assert_eq!(e.custom_waves[0].var_for_tests("a"), 0.75);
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
        let before = e.preset.clone();
        let bad = crate::preset::parse("per_frame_1=zoom=(;\n");
        assert!(e.set_preset(bad).is_err());
        assert_eq!(
            e.preset.scalars.len(),
            before.scalars.len(),
            "failed load must not replace the active preset"
        );
    }
}
