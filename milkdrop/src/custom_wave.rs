//! Custom waves (`wavecode_N_*`) — a straight port of DrawCustomWaves /
//! LoadCustomWavePerFrameEvallibVars / SmoothWave from milkdropfs.cpp.
//!
//! Each wave owns its own EEL context (the original gives each one its own
//! NSEEL VM). Init code runs once at preset load and its `t1..t8` are
//! captured; every frame the read-only inputs and `q1..q8` (from the main
//! context, post-`per_frame`) are re-seeded, `t1..t8` reset to the init
//! values, per-frame code runs, then per-point code runs for each sample.

use eel::{Context, Program, VarRef};
use vis_api::{VIS_POINTS, VisData};

use crate::preset::WaveCode;
use crate::vars::FrameInputs;
use crate::wave::{line, plot};

/// `NUM_WAVEFORM_SAMPLES` in the original (the spectrum variant uses 512).
const WAVEFORM_SAMPLES: i32 = 480;

pub struct CustomWave {
    code: WaveCode,
    ctx: Context,
    prog_frame: Option<Program>,
    prog_point: Option<Program>,
    /// `t1..t8` captured after the init code ran (re-seeded every frame).
    t_init: [f64; 8],
    // Inputs.
    time: VarRef,
    fps: VarRef,
    frame: VarRef,
    progress: VarRef,
    bass: VarRef,
    mid: VarRef,
    treb: VarRef,
    bass_att: VarRef,
    mid_att: VarRef,
    treb_att: VarRef,
    q: [VarRef; 8],
    t: [VarRef; 8],
    // Per-frame outputs.
    r: VarRef,
    g: VarRef,
    b: VarRef,
    a: VarRef,
    samples: VarRef,
    // Per-point I/O.
    sample: VarRef,
    value1: VarRef,
    value2: VarRef,
    x: VarRef,
    y: VarRef,
}

impl std::fmt::Debug for CustomWave {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CustomWave").finish_non_exhaustive()
    }
}

impl CustomWave {
    /// Build one wave's context, compile its code, and run the init block
    /// (capturing `t1..t8`). Compile errors skip that block, like the
    /// original (which shows a warning and keeps going).
    pub fn new(code: &WaveCode, inputs: &FrameInputs) -> Self {
        let mut ctx = Context::new();
        let mut r = |n: &str| ctx.var(n);
        let q = std::array::from_fn(|i| r(&format!("q{}", i + 1)));
        let t = std::array::from_fn(|i| r(&format!("t{}", i + 1)));
        let mut w = Self {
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
            q,
            t,
            r: r("r"),
            g: r("g"),
            b: r("b"),
            a: r("a"),
            samples: r("samples"),
            sample: r("sample"),
            value1: r("value1"),
            value2: r("value2"),
            x: r("x"),
            y: r("y"),
            code: code.clone(),
            prog_frame: None,
            prog_point: None,
            t_init: [0.0; 8],
            ctx,
        };
        w.prog_frame = w.ctx.compile(&code.per_frame).ok();
        w.prog_point = w.ctx.compile(&code.per_point).ok();
        if let Ok(init) = w.ctx.compile(&code.init) {
            w.seed_frame(inputs);
            w.ctx.exec(&init, &VisData::default());
            for (i, tv) in w.t.iter().enumerate() {
                w.t_init[i] = w.ctx.get(*tv);
            }
        }
        w
    }

    /// Test hook: read a variable's current value by name.
    #[cfg(test)]
    pub fn var_for_tests(&mut self, name: &str) -> f64 {
        let v = self.ctx.var(name);
        self.ctx.get(v)
    }

    /// Seed the per-frame inputs + defaults (LoadCustomWavePerFrameEvallibVars).
    fn seed_frame(&mut self, inp: &FrameInputs) {
        let c = &mut self.ctx;
        c.set(self.time, inp.time);
        c.set(self.fps, inp.fps);
        c.set(self.frame, inp.frame);
        c.set(self.progress, inp.progress);
        c.set(self.bass, inp.bass);
        c.set(self.mid, inp.mid);
        c.set(self.treb, inp.treb);
        c.set(self.bass_att, inp.bass_att);
        c.set(self.mid_att, inp.mid_att);
        c.set(self.treb_att, inp.treb_att);
        for (v, val) in self.q.iter().zip(&inp.q) {
            c.set(*v, *val);
        }
        for (v, val) in self.t.iter().zip(&self.t_init) {
            c.set(*v, *val);
        }
        c.set(self.r, self.code.r);
        c.set(self.g, self.code.g);
        c.set(self.b, self.code.b);
        c.set(self.a, self.code.a);
        c.set(self.samples, self.code.samples as f64);
    }

    /// Run this wave's frame: per-frame code, sample prep, per-point code,
    /// smoothing, draw. `wave_scale` is the preset's `fWaveScale`.
    pub fn draw(
        &mut self,
        fb: &mut [u32],
        w: usize,
        h: usize,
        data: &VisData,
        inp: &FrameInputs,
        wave_scale: f64,
    ) {
        if !self.code.enabled {
            return;
        }
        self.seed_frame(inp);
        if let Some(p) = &self.prog_frame {
            let p = p.clone();
            self.ctx.exec(&p, data);
        }

        let nsamples = (self.ctx.get(self.samples) as i32).min(512);
        if nsamples < 2 && !(self.code.use_dots && nsamples >= 1) {
            return;
        }
        let n = nsamples as usize;

        // Fetch + smooth the source data (waveform ±128, spectrum mapped
        // back from wac's log-scaled bytes to a linear magnitude — an
        // approximation of the original's raw FFT scale).
        let max_samples = if self.code.spectrum {
            512
        } else {
            WAVEFORM_SAMPLES
        };
        let fetch = |ch: usize, idx: i32| -> f64 {
            let i = idx.clamp(0, VIS_POINTS as i32 - 1) as usize;
            if self.code.spectrum {
                let s = data.spectrum[ch][i] as f64 / 255.0;
                10f64.powf(s * 4.0 - 2.5)
            } else {
                data.waveform[ch][i] as f64 - 128.0
            }
        };
        let sep = self.code.sep;
        let (j0, j1, step) = if self.code.spectrum {
            (0, 0, (max_samples - sep) as f64 / nsamples as f64)
        } else {
            let base = (max_samples - nsamples) / 2;
            (base - sep / 2, base + sep / 2, 1.0)
        };
        let mix1 = (self.code.smoothing * 0.98).max(0.0).powf(0.5);
        let mix2 = 1.0 - mix1;
        let mut td = [vec![0f64; n], vec![0f64; n]];
        td[0][0] = fetch(0, j0);
        td[1][0] = fetch(1, j1);
        for j in 1..n {
            let s0 = fetch(0, (j as f64 * step) as i32 + j0);
            let s1 = fetch(1, (j as f64 * step) as i32 + j1);
            td[0][j] = s0 * mix2 + td[0][j - 1] * mix1;
            td[1][j] = s1 * mix2 + td[1][j - 1] * mix1;
        }
        // Smooth again, backwards (fixes the asymmetry of the ends).
        for j in (0..n.saturating_sub(1)).rev() {
            td[0][j] = td[0][j] * mix2 + td[0][j + 1] * mix1;
            td[1][j] = td[1][j] * mix2 + td[1][j + 1] * mix1;
        }
        let mult = if self.code.spectrum { 0.15 } else { 0.004 } * self.code.scaling * wave_scale;
        for ch in &mut td {
            for v in ch.iter_mut() {
                *v *= mult;
            }
        }

        // Per-point code → vertex list (pixel space, y down).
        let (aspx, aspy) = if w >= h {
            (1.0, h as f64 / w as f64)
        } else {
            (w as f64 / h as f64, 1.0)
        };
        let frame_rgba = [
            self.ctx.get(self.r),
            self.ctx.get(self.g),
            self.ctx.get(self.b),
            self.ctx.get(self.a),
        ];
        let mut verts: Vec<(f32, f32, u32, u32)> = Vec::with_capacity(n * 2);
        let j_mult = 1.0 / (n as f64 - 1.0).max(1.0);
        let prog_point = self.prog_point.clone();
        let [td0, td1] = &td;
        for (j, (&v1, &v2)) in td0.iter().zip(td1.iter()).enumerate() {
            self.ctx.set(self.sample, j as f64 * j_mult);
            self.ctx.set(self.value1, v1);
            self.ctx.set(self.value2, v2);
            self.ctx.set(self.x, 0.5 + v1);
            self.ctx.set(self.y, 0.5 + v2);
            self.ctx.set(self.r, frame_rgba[0]);
            self.ctx.set(self.g, frame_rgba[1]);
            self.ctx.set(self.b, frame_rgba[2]);
            self.ctx.set(self.a, frame_rgba[3]);
            if let Some(p) = &prog_point {
                self.ctx.exec(p, data);
            }
            // NDC (y up, aspect-corrected like the original), then pixels.
            let ndc_x = (self.ctx.get(self.x) * 2.0 - 1.0) / aspx;
            let ndc_y = (self.ctx.get(self.y) * -2.0 + 1.0) / aspy;
            let px = ((ndc_x + 1.0) * 0.5 * w as f64) as f32;
            let py = ((1.0 - ndc_y) * 0.5 * h as f64) as f32;
            let rgb = diffuse_rgb(&self.ctx, self.r, self.g, self.b);
            verts.push((px, py, rgb, byte(self.ctx.get(self.a))));
        }

        let pts = if self.code.use_dots {
            verts
        } else {
            smooth_wave(&verts)
        };

        // Draw.
        let additive = self.code.additive;
        if self.code.use_dots {
            let size = i32::from(w >= 1024) + 1 + i32::from(self.code.draw_thick);
            for &(x, y, rgb, ab) in &pts {
                let a = ab as f64 / 255.0;
                for oy in 0..size {
                    for ox in 0..size {
                        plot(fb, w, h, x as i32 + ox, y as i32 + oy, rgb, a, additive);
                    }
                }
            }
        } else {
            // Thick line strips draw 4 passes at cumulative 1px offsets
            // (0,0) (1,0) (1,1) (0,1), exactly like the original.
            let passes: &[(f32, f32)] = if self.code.draw_thick {
                &[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]
            } else {
                &[(0.0, 0.0)]
            };
            for &(ox, oy) in passes {
                for pair in pts.windows(2) {
                    let (x0, y0, rgb, ab) = pair[0];
                    let (x1, y1, ..) = pair[1];
                    line(
                        fb,
                        w,
                        h,
                        (x0 + ox) as i32,
                        (y0 + oy) as i32,
                        (x1 + ox) as i32,
                        (y1 + oy) as i32,
                        rgb,
                        ab as f64 / 255.0,
                        additive,
                        false,
                    );
                }
            }
        }
    }
}

/// The original's color packing: `((int)(v*255)) & 0xFF` — it masks rather
/// than clamps, wrap-around and all.
pub(crate) fn byte(v: f64) -> u32 {
    ((v * 255.0) as i64 & 0xff) as u32
}

pub(crate) fn diffuse_rgb(ctx: &Context, r: VarRef, g: VarRef, b: VarRef) -> u32 {
    byte(ctx.get(r)) << 16 | byte(ctx.get(g)) << 8 | byte(ctx.get(b))
}

/// Better-than-linear wave smoothing (SmoothWave): roughly doubles the
/// point count with a -0.15/1.15/1.15/-0.15 4-tap.
fn smooth_wave(vi: &[(f32, f32, u32, u32)]) -> Vec<(f32, f32, u32, u32)> {
    const C1: f32 = -0.15;
    const C2: f32 = 1.15;
    const C3: f32 = 1.15;
    const C4: f32 = -0.15;
    const INV_SUM: f32 = 1.0 / (C1 + C2 + C3 + C4);
    let n = vi.len();
    if n < 2 {
        return vi.to_vec();
    }
    let mut vo = Vec::with_capacity(n * 2);
    let mut i_below = 0usize;
    for i in 0..n - 1 {
        let i_above = (i + 1).min(n - 1);
        let i_above2 = (i + 2).min(n - 1);
        vo.push(vi[i]);
        vo.push((
            (C1 * vi[i_below].0 + C2 * vi[i].0 + C3 * vi[i_above].0 + C4 * vi[i_above2].0)
                * INV_SUM,
            (C1 * vi[i_below].1 + C2 * vi[i].1 + C3 * vi[i_above].1 + C4 * vi[i_above2].1)
                * INV_SUM,
            vi[i].2,
            vi[i].3,
        ));
        i_below = i;
    }
    vo.push(vi[n - 1]);
    vo
}
