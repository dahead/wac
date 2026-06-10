//! Built-in AVS effects. One type per `r_*.cpp` component; the preset loader
//! ([`crate::preset`]) maps builtin component ids to these.

mod color;
mod movement;
mod render;
mod sim;
mod superscope;
mod trans;
pub use color::{ColorModifier, Grain, Mosaic};
pub use movement::{DynamicMovement, Movement};
pub use render::{
    BassSpin, DotFountain, DotGrid, DotPlane, Interferences, MovingParticle, OscRing, OscStar,
    RotatingStars, SimpleSpectrum, Starfield, Timescope,
};
pub use sim::{Bump, Water};
pub use superscope::Superscope;
pub use trans::{
    BlitterFB, ChannelShift, ColorClip, ColorFade, ColorReduction, DynamicShift, FastBright,
    Interleave, Multiplier, OneTone, RotoBlitter, Scatter,
};

/// A recognised-but-unrendered component (assets/engine-state effects we don't
/// model yet: Picture, AVI, SVP, Text, Buffer Save, Custom BPM, Set Render
/// Mode). Keeps the preset structure intact while doing nothing.
#[derive(Debug)]
pub struct Nop(pub &'static str);

impl Effect for Nop {
    fn name(&self) -> &str {
        self.0
    }
    fn render(&mut self, _f: &Frame, _fb: &mut Framebuffer) -> RenderOut {
        RenderOut::NoSwap
    }
}

use crate::effect::{Effect, Frame, RenderOut};
use crate::framebuffer::{Framebuffer, rgb, unrgb};

/// `r_setrendermode` — set the global line/point blend mode for the draw effects
/// that follow it in the list this frame. Draws nothing itself.
#[derive(Debug)]
pub struct SetRenderMode {
    pub blend: crate::blend::Blend,
}

impl Effect for SetRenderMode {
    fn name(&self) -> &str {
        "Set Render Mode"
    }
    fn render(&mut self, _f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        fb.blend_mode = self.blend;
        RenderOut::NoSwap
    }
}

/// `r_clear` — clear the framebuffer. `every_frame` clears each frame; otherwise
/// only the first (and on beat if `on_beat`).
#[derive(Debug)]
pub struct ClearScreen {
    pub color: u32,
    pub every_frame: bool,
    pub on_beat: bool,
    done: bool,
}

impl ClearScreen {
    pub fn new(color: u32, every_frame: bool, on_beat: bool) -> Self {
        Self { color, every_frame, on_beat, done: false }
    }
}

impl Effect for ClearScreen {
    fn name(&self) -> &str {
        "Clear Screen"
    }
    fn render(&mut self, f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let go = self.every_frame || !self.done || (self.on_beat && f.is_beat);
        if go {
            fb.fill(self.color);
            self.done = true;
        }
        RenderOut::NoSwap
    }
}

/// `r_invert` — invert every channel.
#[derive(Debug, Default)]
pub struct Invert;

impl Effect for Invert {
    fn name(&self) -> &str {
        "Invert"
    }
    fn render(&mut self, _f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        for p in &mut fb.current {
            *p = !*p & 0x00FF_FFFF;
        }
        RenderOut::NoSwap
    }
}

/// `r_bright` — adjustable brightness: scale each channel by a factor in 1/16ths.
#[derive(Debug)]
pub struct Brightness {
    /// Per-channel multipliers (0.0..=4.0 typical).
    pub r: f32,
    pub g: f32,
    pub b: f32,
}

impl Brightness {
    pub fn uniform(scale: f32) -> Self {
        Self { r: scale, g: scale, b: scale }
    }
}

impl Effect for Brightness {
    fn name(&self) -> &str {
        "Brightness"
    }
    fn render(&mut self, _f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        for p in &mut fb.current {
            let (r, g, b) = unrgb(*p);
            *p = rgb(
                (r as f32 * self.r).min(255.0) as u8,
                (g as f32 * self.g).min(255.0) as u8,
                (b as f32 * self.b).min(255.0) as u8,
            );
        }
        RenderOut::NoSwap
    }
}

/// `r_blur` — a 3×3 box blur (the common "blur" / "blur more" trans). Renders
/// into `fbout` and swaps.
#[derive(Debug, Default)]
pub struct Blur;

impl Effect for Blur {
    fn name(&self) -> &str {
        "Blur"
    }
    fn render(&mut self, _f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let (w, h) = (fb.w, fb.h);
        if w < 3 || h < 3 {
            return RenderOut::NoSwap;
        }
        let src = &fb.current;
        let dst = &mut fb.fbout;
        for y in 0..h {
            for x in 0..w {
                let xm = x.saturating_sub(1);
                let xp = (x + 1).min(w - 1);
                let ym = y.saturating_sub(1);
                let yp = (y + 1).min(h - 1);
                let mut sr = 0u32;
                let mut sg = 0u32;
                let mut sb = 0u32;
                for &yy in &[ym, y, yp] {
                    for &xx in &[xm, x, xp] {
                        let (r, g, b) = unrgb(src[yy * w + xx]);
                        sr += r as u32;
                        sg += g as u32;
                        sb += b as u32;
                    }
                }
                dst[y * w + x] = rgb((sr / 9) as u8, (sg / 9) as u8, (sb / 9) as u8);
            }
        }
        RenderOut::Swap
    }
}

/// `r_mirror` — mirror the left half onto the right.
#[derive(Debug, Default)]
pub struct Mirror;

impl Effect for Mirror {
    fn name(&self) -> &str {
        "Mirror"
    }
    fn render(&mut self, _f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let w = fb.w;
        for y in 0..fb.h {
            let row = y * w;
            for x in 0..w / 2 {
                fb.current[row + w - 1 - x] = fb.current[row + x];
            }
        }
        RenderOut::NoSwap
    }
}

/// `r_comment` — a no-op text annotation in a preset.
#[derive(Debug, Default)]
pub struct Comment;

impl Effect for Comment {
    fn name(&self) -> &str {
        "Comment"
    }
    fn render(&mut self, _f: &Frame, _fb: &mut Framebuffer) -> RenderOut {
        RenderOut::NoSwap
    }
}

/// `r_fadeout` — fade every pixel toward a target colour by a fixed amount.
#[derive(Debug)]
pub struct FadeOut {
    pub amount: u8,
    pub target: u32,
}

impl Default for FadeOut {
    fn default() -> Self {
        Self { amount: 16, target: 0 }
    }
}

impl Effect for FadeOut {
    fn name(&self) -> &str {
        "Fadeout"
    }
    fn render(&mut self, _f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let (tr, tg, tb) = unrgb(self.target);
        let a = self.amount;
        let step = |c: u8, t: u8| -> u8 {
            if c > t {
                c.saturating_sub(a).max(t)
            } else {
                (c + a).min(t)
            }
        };
        for p in &mut fb.current {
            let (r, g, b) = unrgb(*p);
            *p = rgb(step(r, tr), step(g, tg), step(b, tb));
        }
        RenderOut::NoSwap
    }
}
