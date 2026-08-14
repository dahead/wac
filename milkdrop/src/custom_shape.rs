//! Custom shapes (`shapecode_N_*`) — a port of DrawCustomShapes /
//! LoadCustomShapePerFrameEvallibVars from milkdropfs.cpp: an n-gon triangle
//! fan with a center→edge color gradient (optionally textured from the
//! warped framebuffer) plus an outlined border, drawn once per instance
//! with `instance` exposed to the per-frame code.

use eel::{Context, Program, VarRef};
use vis_api::VisData;

use crate::draw::{Blend, DrawList, Vertex};
use crate::preset::ShapeCode;
use crate::vars::FrameInputs;

pub struct CustomShape {
    code: ShapeCode,
    ctx: Context,
    prog_frame: Option<Program>,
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
    q: [VarRef; 32],
    t: [VarRef; 8],
    // Per-frame I/O.
    x: VarRef,
    y: VarRef,
    rad: VarRef,
    ang: VarRef,
    tex_ang: VarRef,
    tex_zoom: VarRef,
    sides: VarRef,
    textured: VarRef,
    instance: VarRef,
    num_inst: VarRef,
    additive: VarRef,
    thick: VarRef,
    r: VarRef,
    g: VarRef,
    b: VarRef,
    a: VarRef,
    r2: VarRef,
    g2: VarRef,
    b2: VarRef,
    a2: VarRef,
    border_r: VarRef,
    border_g: VarRef,
    border_b: VarRef,
    border_a: VarRef,
}

impl std::fmt::Debug for CustomShape {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("CustomShape").finish_non_exhaustive()
    }
}

impl CustomShape {
    /// Build one shape's context, compile its per-frame code, run the init
    /// block once, and capture `t1..t8`.
    pub fn new(code: &ShapeCode, inputs: &FrameInputs) -> Self {
        let mut ctx = Context::new();
        let mut r = |n: &str| ctx.var(n);
        let q = std::array::from_fn(|i| r(&format!("q{}", i + 1)));
        let t = std::array::from_fn(|i| r(&format!("t{}", i + 1)));
        let mut s = Self {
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
            x: r("x"),
            y: r("y"),
            rad: r("rad"),
            ang: r("ang"),
            tex_ang: r("tex_ang"),
            tex_zoom: r("tex_zoom"),
            sides: r("sides"),
            textured: r("textured"),
            instance: r("instance"),
            num_inst: r("num_inst"),
            additive: r("additive"),
            thick: r("thick"),
            r: r("r"),
            g: r("g"),
            b: r("b"),
            a: r("a"),
            r2: r("r2"),
            g2: r("g2"),
            b2: r("b2"),
            a2: r("a2"),
            border_r: r("border_r"),
            border_g: r("border_g"),
            border_b: r("border_b"),
            border_a: r("border_a"),
            code: code.clone(),
            prog_frame: None,
            t_init: [0.0; 8],
            ctx,
        };
        s.prog_frame = s.ctx.compile(&code.per_frame).ok();
        if let Ok(init) = s.ctx.compile(&code.init) {
            s.seed_frame(inputs, 0);
            s.ctx.exec(&init, &VisData::default());
            for (i, tv) in s.t.iter().enumerate() {
                s.t_init[i] = s.ctx.get(*tv);
            }
        }
        s
    }

    /// Seed the per-frame vars (LoadCustomShapePerFrameEvallibVars).
    fn seed_frame(&mut self, inp: &FrameInputs, instance: i32) {
        let code = &self.code;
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
        c.set(self.x, code.x);
        c.set(self.y, code.y);
        c.set(self.rad, code.rad);
        c.set(self.ang, code.ang);
        c.set(self.tex_zoom, code.tex_zoom);
        c.set(self.tex_ang, code.tex_ang);
        c.set(self.sides, code.sides as f64);
        c.set(self.additive, code.additive as u8 as f64);
        c.set(self.textured, code.textured as u8 as f64);
        c.set(self.num_inst, code.instances as f64);
        c.set(self.instance, instance as f64);
        c.set(self.thick, code.thick_outline as u8 as f64);
        c.set(self.r, code.r);
        c.set(self.g, code.g);
        c.set(self.b, code.b);
        c.set(self.a, code.a);
        c.set(self.r2, code.r2);
        c.set(self.g2, code.g2);
        c.set(self.b2, code.b2);
        c.set(self.a2, code.a2);
        c.set(self.border_r, code.border_r);
        c.set(self.border_g, code.border_g);
        c.set(self.border_b, code.border_b);
        c.set(self.border_a, code.border_a);
    }

    /// Emit all instances of this shape into `list`. `alpha_mult` is the
    /// preset-blend crossfade (1.0 outside a blend); it multiplies inside
    /// the original's masked (not clamped) byte conversion.
    pub fn draw(
        &mut self,
        list: &mut DrawList,
        w: usize,
        h: usize,
        data: &VisData,
        inp: &FrameInputs,
        alpha_mult: f64,
    ) {
        if !self.code.enabled {
            return;
        }
        // The original samples m_lpVS[0] (the warped frame the shapes are
        // being drawn onto); a snapshot pins that down so a shape can't feed
        // on itself mid-rasterization.
        if self.code.textured {
            list.snapshot();
        }
        let aspy = if w >= h { h as f64 / w as f64 } else { 1.0 };
        let prog = self.prog_frame.clone();

        for instance in 0..self.code.instances {
            self.seed_frame(inp, instance);
            if let Some(p) = &prog {
                self.ctx.exec(p, data);
            }
            let sides = (self.ctx.get(self.sides) as i32).clamp(3, 100) as usize;
            let additive = self.ctx.get(self.additive) != 0.0;
            let blend = if additive {
                Blend::Additive
            } else {
                Blend::Alpha
            };
            let textured = self.ctx.get(self.textured) != 0.0 && self.code.textured;

            // Fan vertices in pixel space; UV ring for the textured variant.
            let cx_ndc = self.ctx.get(self.x) * 2.0 - 1.0;
            let cy_ndc = self.ctx.get(self.y) * -2.0 + 1.0;
            let rad = self.ctx.get(self.rad);
            let ang = self.ctx.get(self.ang);
            let t_ang = self.ctx.get(self.tex_ang);
            let t_zoom = self.ctx.get(self.tex_zoom).abs().max(1e-6);
            // MilkDrop's 2D projection puts NDC y=-1 at the TOP of the
            // screen (ortho with negative height), so py = (1 + ny)/2.
            let to_px = |nx: f64, ny: f64| -> (f32, f32) {
                (
                    ((nx + 1.0) * 0.5 * w as f64) as f32,
                    ((ny + 1.0) * 0.5 * h as f64) as f32,
                )
            };
            let center = to_px(cx_ndc, cy_ndc);
            let quarter = std::f64::consts::PI * 0.25;
            let mut ring: Vec<((f32, f32), (f32, f32))> = Vec::with_capacity(sides + 1);
            for j in 0..sides {
                let tfrac = j as f64 / sides as f64;
                let th = tfrac * std::f64::consts::TAU + ang + quarter;
                let p = to_px(cx_ndc + rad * th.cos() * aspy, cy_ndc + rad * th.sin());
                let th2 = tfrac * std::f64::consts::TAU + t_ang + quarter;
                let uv = (
                    (0.5 + 0.5 * th2.cos() / t_zoom * aspy) as f32,
                    (0.5 + 0.5 * th2.sin() / t_zoom) as f32,
                );
                ring.push((p, uv));
            }
            ring.push(ring[0]);

            // The fan's gouraud gradient: the center vertex carries color 1,
            // the whole ring color 2 (barycentric interpolation then matches
            // the original's center→edge lerp exactly).
            let vert = |((x, y), (u, v)): ((f32, f32), (f32, f32)), rgb: u32, a: u32| Vertex {
                x,
                y,
                u,
                v,
                rgb,
                a: a as f32 / 255.0,
            };
            let c1 = (
                crate::custom_wave::diffuse_rgb(&self.ctx, self.r, self.g, self.b),
                crate::custom_wave::byte(self.ctx.get(self.a) * alpha_mult),
            );
            let c2 = (
                crate::custom_wave::diffuse_rgb(&self.ctx, self.r2, self.g2, self.b2),
                crate::custom_wave::byte(self.ctx.get(self.a2) * alpha_mult),
            );
            let vc = vert((center, (0.5, 0.5)), c1.0, c1.1);
            for pair in ring.windows(2) {
                list.tri(
                    blend,
                    textured,
                    vc,
                    vert(pair[0], c2.0, c2.1),
                    vert(pair[1], c2.0, c2.1),
                );
            }

            // Border: a line loop around the ring, 4 offset passes if thick.
            let border_a = self.ctx.get(self.border_a);
            if border_a > 0.0 {
                let brgb = crate::custom_wave::diffuse_rgb(
                    &self.ctx,
                    self.border_r,
                    self.border_g,
                    self.border_b,
                );
                let ba = crate::custom_wave::byte(border_a * alpha_mult) as f32 / 255.0;
                let thick = self.ctx.get(self.thick) != 0.0;
                let passes: &[(f32, f32)] = if thick {
                    &[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]
                } else {
                    &[(0.0, 0.0)]
                };
                for &(ox, oy) in passes {
                    for pair in ring.windows(2) {
                        let (p0, _) = pair[0];
                        let (p1, _) = pair[1];
                        list.seg(
                            blend,
                            Vertex::flat(p0.0 + ox, p0.1 + oy, brgb, ba),
                            Vertex::flat(p1.0 + ox, p1.1 + oy, brgb, ba),
                        );
                    }
                }
            }
        }
    }
}
