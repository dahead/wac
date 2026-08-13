//! Colour/raster effects: **Color Modifier** (`r_dcolormod`, EEL per-channel
//! lookup table), **Mosaic** (`r_mosaic`, blocky downsample), and **Grain**
//! (`r_grain`, per-pixel noise).

use crate::eel::{Context, Program, VarRef};
use crate::effect::{Effect, Frame, RenderOut};
use crate::framebuffer::{Framebuffer, rgb, unrgb};

/// Color Modifier (`r_dcolormod`): each frame, build a 256-entry per-channel
/// lookup table by running the EEL over input intensities `0..1` (assigned to
/// `red`/`green`/`blue`), then remap every pixel through it.
pub struct ColorModifier {
    ctx: Context,
    init: Program,
    frame: Program,
    beat: Program,
    level: Program,
    init_done: bool,
    v_red: VarRef,
    v_green: VarRef,
    v_blue: VarRef,
    v_beat: VarRef,
    lut: [[u8; 256]; 3],
    recompute_every_frame: bool,
    built: bool,
}

impl std::fmt::Debug for ColorModifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ColorModifier").finish_non_exhaustive()
    }
}

impl ColorModifier {
    pub fn from_config(
        level: &str,
        frame: &str,
        beat: &str,
        init: &str,
        recompute_every_frame: bool,
    ) -> Result<Self, String> {
        let mut ctx = Context::new();
        let v_red = ctx.var("red");
        let v_green = ctx.var("green");
        let v_blue = ctx.var("blue");
        let v_beat = ctx.var("beat");
        let init = ctx.compile(init)?;
        let frame = ctx.compile(frame)?;
        let beat = ctx.compile(beat)?;
        let level = ctx.compile(level)?;
        Ok(Self {
            ctx,
            init,
            frame,
            beat,
            level,
            init_done: false,
            v_red,
            v_green,
            v_blue,
            v_beat,
            lut: [[0; 256]; 3],
            recompute_every_frame,
            built: false,
        })
    }

    fn rebuild_lut(&mut self, f: &Frame) {
        for v in 0..256 {
            let x = v as f64 / 255.0;
            self.ctx.set(self.v_red, x);
            self.ctx.set(self.v_green, x);
            self.ctx.set(self.v_blue, x);
            self.ctx.exec(&self.level, f.data);
            let clamp = |c: f64| (c.clamp(0.0, 1.0) * 255.0) as u8;
            self.lut[0][v] = clamp(self.ctx.get(self.v_red));
            self.lut[1][v] = clamp(self.ctx.get(self.v_green));
            self.lut[2][v] = clamp(self.ctx.get(self.v_blue));
        }
        self.built = true;
    }
}

impl Effect for ColorModifier {
    fn name(&self) -> &str {
        "Color Modifier"
    }
    fn render(&mut self, f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        self.ctx.set(self.v_beat, if f.is_beat { 1.0 } else { 0.0 });
        if !self.init_done {
            self.ctx.exec(&self.init, f.data);
            self.init_done = true;
        }
        self.ctx.exec(&self.frame, f.data);
        if f.is_beat {
            self.ctx.exec(&self.beat, f.data);
        }
        if self.recompute_every_frame || !self.built || f.is_beat {
            self.rebuild_lut(f);
        }
        for p in &mut fb.current {
            let (r, g, b) = unrgb(*p);
            *p = rgb(
                self.lut[0][r as usize],
                self.lut[1][g as usize],
                self.lut[2][b as usize],
            );
        }
        RenderOut::NoSwap
    }
}

/// Mosaic (`r_mosaic`): replicate the top-left pixel of each `block`×`block`
/// cell across the cell (blocky downsample).
#[derive(Debug)]
pub struct Mosaic {
    pub block: usize,
}

impl Default for Mosaic {
    fn default() -> Self {
        Self { block: 8 }
    }
}

impl Effect for Mosaic {
    fn name(&self) -> &str {
        "Mosaic"
    }
    fn render(&mut self, _f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let b = self.block.max(1);
        if b == 1 {
            return RenderOut::NoSwap;
        }
        let (w, h) = (fb.w, fb.h);
        for by in (0..h).step_by(b) {
            for bx in (0..w).step_by(b) {
                let src = fb.current[by * w + bx];
                for y in by..(by + b).min(h) {
                    for x in bx..(bx + b).min(w) {
                        fb.current[y * w + x] = src;
                    }
                }
            }
        }
        RenderOut::NoSwap
    }
}

/// Grain (`r_grain`): per-pixel random brightness noise.
#[derive(Debug)]
pub struct Grain {
    pub amount: u8,
    rng: u32,
}

impl Default for Grain {
    fn default() -> Self {
        Self {
            amount: 40,
            rng: 0x1234_5678,
        }
    }
}

impl Grain {
    #[inline]
    fn next(&mut self) -> u32 {
        // xorshift32
        let mut x = self.rng;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.rng = x;
        x
    }
}

impl Effect for Grain {
    fn name(&self) -> &str {
        "Grain"
    }
    fn render(&mut self, _f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let amt = self.amount as i32;
        if amt == 0 {
            return RenderOut::NoSwap;
        }
        for i in 0..fb.current.len() {
            let n = (self.next() % (amt as u32 * 2 + 1)) as i32 - amt;
            let (r, g, b) = unrgb(fb.current[i]);
            let adj = |c: u8| (c as i32 + n).clamp(0, 255) as u8;
            fb.current[i] = rgb(adj(r), adj(g), adj(b));
        }
        RenderOut::NoSwap
    }
}
