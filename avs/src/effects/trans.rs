//! Transform / colour-filter effects that operate on the framebuffer pixels:
//! Channel Shift, Multiplier, Color Reduction, One Tone, Color Clip, Fast
//! Bright, Scatter, Interleave, Color Fade, Roto Blitter, Blitter Feedback,
//! and the EEL-driven Dynamic Shift.

use crate::blend::{Blend, blend_pixel};
use crate::eel::{Context, Program, VarRef};
use crate::effect::{Effect, Frame, RenderOut};
use crate::framebuffer::{Framebuffer, rgb, unrgb};

fn sample_nearest(src: &[u32], w: usize, h: usize, x: f32, y: f32, wrap: bool) -> u32 {
    let (xi, yi) = if wrap {
        ((x.rem_euclid(w as f32)) as usize % w, (y.rem_euclid(h as f32)) as usize % h)
    } else {
        ((x.clamp(0.0, w as f32 - 1.0)) as usize, (y.clamp(0.0, h as f32 - 1.0)) as usize)
    };
    src[yi * w + xi]
}

/// Channel Shift (`r_chanshift`): permute the RGB channels.
#[derive(Debug)]
pub struct ChannelShift {
    /// 0=RGB,1=RBG,2=BRG,3=BGR,4=GBR,5=GRB.
    pub mode: u8,
}

impl Default for ChannelShift {
    fn default() -> Self {
        Self { mode: 3 } // BGR (swap R/B) — the common default
    }
}

impl Effect for ChannelShift {
    fn name(&self) -> &str {
        "Channel Shift"
    }
    fn render(&mut self, _f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        for p in &mut fb.current {
            let (r, g, b) = unrgb(*p);
            *p = match self.mode % 6 {
                0 => rgb(r, g, b),
                1 => rgb(r, b, g),
                2 => rgb(b, r, g),
                3 => rgb(b, g, r),
                4 => rgb(g, b, r),
                _ => rgb(g, r, b),
            };
        }
        RenderOut::NoSwap
    }
}

/// Multiplier (`r_multiplier`): scale every channel by a power of two.
#[derive(Debug)]
pub struct Multiplier {
    /// 0:×8 1:×4 2:×2 3:×0.5 4:×0.25 5:×0.125 (others: identity).
    pub mode: u8,
}

impl Default for Multiplier {
    fn default() -> Self {
        Self { mode: 2 }
    }
}

impl Effect for Multiplier {
    fn name(&self) -> &str {
        "Multiplier"
    }
    fn render(&mut self, _f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        for p in &mut fb.current {
            let (r, g, b) = unrgb(*p);
            let f = |c: u8| -> u8 {
                let v = c as i32;
                match self.mode {
                    0 => (v << 3).min(255) as u8,
                    1 => (v << 2).min(255) as u8,
                    2 => (v << 1).min(255) as u8,
                    3 => (v >> 1) as u8,
                    4 => (v >> 2) as u8,
                    5 => (v >> 3) as u8,
                    _ => c,
                }
            };
            *p = rgb(f(r), f(g), f(b));
        }
        RenderOut::NoSwap
    }
}

/// Color Reduction (`r_colorreduction`): keep only the top `bits` per channel.
#[derive(Debug)]
pub struct ColorReduction {
    pub bits: u8,
}

impl Default for ColorReduction {
    fn default() -> Self {
        Self { bits: 4 }
    }
}

impl Effect for ColorReduction {
    fn name(&self) -> &str {
        "Color Reduction"
    }
    fn render(&mut self, _f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let bits = self.bits.clamp(1, 8);
        let mask = !0u8 << (8 - bits);
        for p in &mut fb.current {
            let (r, g, b) = unrgb(*p);
            *p = rgb(r & mask, g & mask, b & mask);
        }
        RenderOut::NoSwap
    }
}

/// One Tone (`r_onetone`): map luminance onto a single tint colour.
#[derive(Debug)]
pub struct OneTone {
    pub color: u32,
    pub invert: bool,
    pub blend: Blend,
}

impl Default for OneTone {
    fn default() -> Self {
        Self { color: 0x00FF_8040, invert: false, blend: Blend::Replace }
    }
}

impl Effect for OneTone {
    fn name(&self) -> &str {
        "One Tone"
    }
    fn render(&mut self, _f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let (tr, tg, tb) = unrgb(self.color);
        for p in &mut fb.current {
            let (r, g, b) = unrgb(*p);
            let mut l = ((r as u32 * 77 + g as u32 * 150 + b as u32 * 29) >> 8) as u8;
            if self.invert {
                l = 255 - l;
            }
            let scale = |t: u8| ((t as u32 * l as u32) / 255) as u8;
            let tinted = rgb(scale(tr), scale(tg), scale(tb));
            *p = blend_pixel(self.blend, *p, tinted);
        }
        RenderOut::NoSwap
    }
}

/// Color Clip (`r_contrast`): clamp channels below a threshold down to black
/// (a simple contrast boost; the full mode/colour matrix is not modelled).
#[derive(Debug)]
pub struct ColorClip {
    pub threshold: u8,
}

impl Default for ColorClip {
    fn default() -> Self {
        Self { threshold: 32 }
    }
}

impl Effect for ColorClip {
    fn name(&self) -> &str {
        "Color Clip"
    }
    fn render(&mut self, _f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let t = self.threshold;
        for p in &mut fb.current {
            let (r, g, b) = unrgb(*p);
            let c = |v: u8| if v < t { 0 } else { v };
            *p = rgb(c(r), c(g), c(b));
        }
        RenderOut::NoSwap
    }
}

/// Fast Bright (`r_fastbright`): cheap ×2 or ÷2 brightness.
#[derive(Debug, Default)]
pub struct FastBright {
    /// 0:×2 1:÷2 (else identity).
    pub mode: u8,
}

impl Effect for FastBright {
    fn name(&self) -> &str {
        "Fast Bright"
    }
    fn render(&mut self, _f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        for p in &mut fb.current {
            let (r, g, b) = unrgb(*p);
            *p = match self.mode {
                0 => rgb((r as u16 * 2).min(255) as u8, (g as u16 * 2).min(255) as u8, (b as u16 * 2).min(255) as u8),
                1 => rgb(r >> 1, g >> 1, b >> 1),
                _ => *p,
            };
        }
        RenderOut::NoSwap
    }
}

/// Scatter (`r_scat`): jitter each pixel by a small random offset.
#[derive(Debug)]
pub struct Scatter {
    rng: u32,
}

impl Default for Scatter {
    fn default() -> Self {
        Self { rng: 0x9e37_79b9 }
    }
}

impl Effect for Scatter {
    fn name(&self) -> &str {
        "Scatter"
    }
    fn render(&mut self, _f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let (w, h) = (fb.w, fb.h);
        if w < 4 || h < 4 {
            return RenderOut::NoSwap;
        }
        let src = &fb.current;
        let dst = &mut fb.fbout;
        let mut s = self.rng;
        let mut next = || {
            s ^= s << 13;
            s ^= s >> 17;
            s ^= s << 5;
            s
        };
        for y in 0..h {
            for x in 0..w {
                let dx = (next() % 5) as i32 - 2;
                let dy = (next() % 5) as i32 - 2;
                let sx = (x as i32 + dx).clamp(0, w as i32 - 1) as usize;
                let sy = (y as i32 + dy).clamp(0, h as i32 - 1) as usize;
                dst[y * w + x] = src[sy * w + sx];
            }
        }
        self.rng = s;
        RenderOut::Swap
    }
}

/// Interleave (`r_interleave`): dim alternating columns/rows toward a colour.
#[derive(Debug)]
pub struct Interleave {
    pub x: usize,
    pub y: usize,
    pub color: u32,
}

impl Default for Interleave {
    fn default() -> Self {
        Self { x: 2, y: 2, color: 0 }
    }
}

impl Effect for Interleave {
    fn name(&self) -> &str {
        "Interleave"
    }
    fn render(&mut self, _f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let (w, h) = (fb.w, fb.h);
        let (xp, yp) = (self.x.max(1), self.y.max(1));
        for y in 0..h {
            for x in 0..w {
                if (x / xp + y / yp) % 2 == 0 {
                    let i = y * w + x;
                    fb.current[i] = blend_pixel(Blend::FiftyFifty, fb.current[i], self.color);
                }
            }
        }
        RenderOut::NoSwap
    }
}

/// Color Fade (`r_colorfade`): drift each channel toward the pixel's average,
/// producing slow colour cycling.
#[derive(Debug, Default)]
pub struct ColorFade;

impl Effect for ColorFade {
    fn name(&self) -> &str {
        "Color Fade"
    }
    fn render(&mut self, _f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        for p in &mut fb.current {
            let (r, g, b) = unrgb(*p);
            let avg = ((r as u16 + g as u16 + b as u16) / 3) as i16;
            let drift = |c: u8| {
                let d = (avg - c as i16).signum();
                (c as i16 + d).clamp(0, 255) as u8
            };
            *p = rgb(drift(r), drift(g), drift(b));
        }
        RenderOut::NoSwap
    }
}

/// Roto Blitter (`r_rotblit`): continuously rotate + zoom the framebuffer.
#[derive(Debug)]
pub struct RotoBlitter {
    angle: f32,
    zoom: f32,
    speed: f32,
}

impl Default for RotoBlitter {
    fn default() -> Self {
        Self { angle: 0.0, zoom: 1.02, speed: 0.03 }
    }
}

impl Effect for RotoBlitter {
    fn name(&self) -> &str {
        "Roto Blitter"
    }
    fn render(&mut self, _f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let (w, h) = (fb.w, fb.h);
        self.angle += self.speed;
        let (sa, ca) = (self.angle.sin() / self.zoom, self.angle.cos() / self.zoom);
        let (cx, cy) = (w as f32 * 0.5, h as f32 * 0.5);
        let src = &fb.current;
        let dst = &mut fb.fbout;
        for y in 0..h {
            for x in 0..w {
                let dx = x as f32 - cx;
                let dy = y as f32 - cy;
                let sx = cx + dx * ca - dy * sa;
                let sy = cy + dx * sa + dy * ca;
                dst[y * w + x] = sample_nearest(src, w, h, sx, sy, true);
            }
        }
        RenderOut::Swap
    }
}

/// Blitter Feedback (`r_blit`): zoom the image about its centre and blend the
/// zoomed copy back over the original (classic feedback tunnel).
#[derive(Debug)]
pub struct BlitterFB {
    pub zoom: f32,
}

impl Default for BlitterFB {
    fn default() -> Self {
        Self { zoom: 1.03 }
    }
}

impl Effect for BlitterFB {
    fn name(&self) -> &str {
        "Blitter Feedback"
    }
    fn render(&mut self, _f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let (w, h) = (fb.w, fb.h);
        let (cx, cy) = (w as f32 * 0.5, h as f32 * 0.5);
        let inv = 1.0 / self.zoom;
        let src = fb.current.clone();
        for y in 0..h {
            for x in 0..w {
                let sx = cx + (x as f32 - cx) * inv;
                let sy = cy + (y as f32 - cy) * inv;
                let z = sample_nearest(&src, w, h, sx, sy, false);
                let i = y * w + x;
                // 50/50 with the original (AVS's feedback blend), which reaches an
                // equilibrium. `Maximum` here is monotonic and saturates the whole
                // frame to white over a few seconds of feedback.
                fb.current[i] = blend_pixel(Blend::FiftyFifty, src[i], z);
            }
        }
        RenderOut::NoSwap
    }
}

/// Dynamic Shift (`r_shift`): EEL computes a single `(x, y)` translation per
/// frame; the whole image is shifted by it.
pub struct DynamicShift {
    ctx: Context,
    init: Program,
    frame: Program,
    beat: Program,
    init_done: bool,
    v_x: VarRef,
    v_y: VarRef,
    v_b: VarRef,
    v_w: VarRef,
    v_h: VarRef,
    wrap: bool,
}

impl std::fmt::Debug for DynamicShift {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DynamicShift").finish_non_exhaustive()
    }
}

impl DynamicShift {
    pub fn from_config(
        frame: &str,
        init: &str,
        beat: &str,
        wrap: bool,
    ) -> Result<Self, String> {
        let mut ctx = Context::new();
        let v_x = ctx.var("x");
        let v_y = ctx.var("y");
        let v_b = ctx.var("b");
        let v_w = ctx.var("w");
        let v_h = ctx.var("h");
        let init = ctx.compile(init)?;
        let frame = ctx.compile(frame)?;
        let beat = ctx.compile(beat)?;
        Ok(Self {
            ctx,
            init,
            frame,
            beat,
            init_done: false,
            v_x,
            v_y,
            v_b,
            v_w,
            v_h,
            wrap,
        })
    }
}

impl Effect for DynamicShift {
    fn name(&self) -> &str {
        "Dynamic Shift"
    }
    fn render(&mut self, f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let (w, h) = (fb.w, fb.h);
        self.ctx.set(self.v_w, w as f64);
        self.ctx.set(self.v_h, h as f64);
        self.ctx.set(self.v_b, if f.is_beat { 1.0 } else { 0.0 });
        if !self.init_done {
            self.ctx.exec(&self.init, f.data);
            self.init_done = true;
        }
        self.ctx.exec(&self.frame, f.data);
        if f.is_beat {
            self.ctx.exec(&self.beat, f.data);
        }
        let dx = self.ctx.get(self.v_x).round() as i32;
        let dy = self.ctx.get(self.v_y).round() as i32;
        if dx == 0 && dy == 0 {
            return RenderOut::NoSwap;
        }
        let src = &fb.current;
        let dst = &mut fb.fbout;
        for y in 0..h {
            for x in 0..w {
                let (sx, sy) = (x as i32 - dx, y as i32 - dy);
                let p = if self.wrap {
                    src[(sy.rem_euclid(h as i32)) as usize * w + (sx.rem_euclid(w as i32)) as usize]
                } else if sx >= 0 && sy >= 0 && sx < w as i32 && sy < h as i32 {
                    src[sy as usize * w + sx as usize]
                } else {
                    0
                };
                dst[y * w + x] = p;
            }
        }
        RenderOut::Swap
    }
}
