//! Superscope (`r_sscope`) — the flagship EEL-driven render effect. Runs
//! `init`/`frame`/`beat` once per frame and `point` once per scope point,
//! plotting the resulting `(x, y)` with the script-chosen colour.

use vis_api::{VIS_POINTS, VisData};

use crate::blend::Blend;
use crate::eel::{Context, Program, VarRef};
use crate::effect::{Effect, Frame, RenderOut};
use crate::framebuffer::{Framebuffer, rgb};

pub struct Superscope {
    ctx: Context,
    init: Program,
    frame: Program,
    beat: Program,
    point: Program,
    init_done: bool,
    // bound variable registers
    v_n: VarRef,
    v_b: VarRef,
    v_x: VarRef,
    v_y: VarRef,
    v_i: VarRef,
    v_v: VarRef,
    v_w: VarRef,
    v_h: VarRef,
    v_red: VarRef,
    v_green: VarRef,
    v_blue: VarRef,
    v_skip: VarRef,
    v_drawmode: VarRef,
    blend: Blend,
}

impl std::fmt::Debug for Superscope {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Superscope").finish_non_exhaustive()
    }
}

impl Superscope {
    /// Build from the four code blocks. Errors if any block fails to compile.
    pub fn new(init: &str, frame: &str, beat: &str, point: &str) -> Result<Self, String> {
        let mut ctx = Context::new();
        // Pre-register the documented variables so they share registers across blocks.
        let v_n = ctx.var("n");
        let v_b = ctx.var("b");
        let v_x = ctx.var("x");
        let v_y = ctx.var("y");
        let v_i = ctx.var("i");
        let v_v = ctx.var("v");
        let v_w = ctx.var("w");
        let v_h = ctx.var("h");
        let v_red = ctx.var("red");
        let v_green = ctx.var("green");
        let v_blue = ctx.var("blue");
        let v_skip = ctx.var("skip");
        let v_drawmode = ctx.var("drawmode");
        // `linesize` and `t` are usable in scripts but the engine doesn't read
        // them back, so we register them without keeping handles.
        ctx.var("linesize");
        ctx.var("t");
        let init = ctx.compile(init)?;
        let frame = ctx.compile(frame)?;
        let beat = ctx.compile(beat)?;
        let point = ctx.compile(point)?;
        Ok(Self {
            ctx,
            init,
            frame,
            beat,
            point,
            init_done: false,
            v_n,
            v_b,
            v_x,
            v_y,
            v_i,
            v_v,
            v_w,
            v_h,
            v_red,
            v_green,
            v_blue,
            v_skip,
            v_drawmode,
            blend: Blend::Additive,
        })
    }

    /// A reasonable default scope (the classic spiral waveform) for when no
    /// preset is loaded.
    pub fn default_scope() -> Self {
        Self::new(
            "n=256",
            "t=t-0.05",
            "",
            "d=i+v*0.2; r=t+i*12.566; x=cos(r)*d; y=sin(r)*d; red=1; green=0.6; blue=0.2; drawmode=1",
        )
        .expect("default scope compiles")
    }
}

#[inline]
fn chan_u8(c: f64) -> u8 {
    (c.clamp(0.0, 1.0) * 255.0) as u8
}

impl Effect for Superscope {
    fn name(&self) -> &str {
        "Superscope"
    }

    fn render(&mut self, f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let data: &VisData = f.data;
        self.ctx.set(self.v_w, fb.w as f64);
        self.ctx.set(self.v_h, fb.h as f64);
        self.ctx.set(self.v_b, if f.is_beat { 1.0 } else { 0.0 });

        if !self.init_done {
            self.ctx.set(self.v_n, 256.0);
            self.ctx.exec(&self.init, data);
            self.init_done = true;
        }
        self.ctx.exec(&self.frame, data);
        if f.is_beat {
            self.ctx.exec(&self.beat, data);
        }

        let n = self.ctx.get(self.v_n).max(0.0) as usize;
        let n = n.min(4096);
        let mut prev: Option<(i32, i32)> = None;
        for k in 0..n {
            let i = if n > 1 { k as f64 / (n as f64 - 1.0) } else { 0.0 };
            // Provide v = waveform value at this point (centre channel).
            let si = (i * (VIS_POINTS as f64 - 1.0)) as usize;
            let v = ((data.waveform[0][si] as f64 + data.waveform[1][si] as f64) * 0.5 - 128.0)
                / 128.0;
            self.ctx.set(self.v_i, i);
            self.ctx.set(self.v_v, v);
            self.ctx.exec(&self.point, data);

            let x = self.ctx.get(self.v_x);
            let y = self.ctx.get(self.v_y);
            let color = rgb(
                chan_u8(self.ctx.get(self.v_red)),
                chan_u8(self.ctx.get(self.v_green)),
                chan_u8(self.ctx.get(self.v_blue)),
            );
            // map [-1,1] -> screen
            let px = ((x + 1.0) * 0.5 * (fb.w as f64 - 1.0)) as i32;
            let py = ((y + 1.0) * 0.5 * (fb.h as f64 - 1.0)) as i32;
            let lines = self.ctx.get(self.v_drawmode) > 0.0;
            let skip = self.ctx.get(self.v_skip) != 0.0;
            self.ctx.set(self.v_skip, 0.0);
            if !skip {
                if lines {
                    if let Some((qx, qy)) = prev {
                        fb.line(qx, qy, px, py, color, self.blend);
                    } else {
                        fb.plot(px, py, color, self.blend);
                    }
                } else {
                    fb.plot(px, py, color, self.blend);
                }
            }
            prev = Some((px, py));
        }
        RenderOut::NoSwap
    }
}
