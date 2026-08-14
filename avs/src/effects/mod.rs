//! Built-in AVS effects. One type per `r_*.cpp` component; the preset loader
//! ([`crate::preset`]) maps builtin component ids to these.

mod avi;
mod blit;
mod blur;
mod bpm;
mod color;
mod ddm;
mod dmove;
mod movement;
mod picture;
mod render;
mod sim;
mod stack;
mod superscope;
mod text;
mod trans;
pub use avi::Avi;
pub use blit::{BlitterFB, RotoBlitter};
pub use blur::{Blur, BlurLevel};
pub use bpm::CustomBpm;
pub use color::{ColorModifier, Grain, Mosaic};
pub use ddm::DynamicDistanceModifier;
pub use dmove::DynamicMovement;
pub use movement::Movement;
pub use picture::Picture;
pub use render::{
    BassSpin, DotFountain, DotGrid, DotPlane, Interferences, MovingParticle, OscRing, OscStar,
    RotatingStars, SimpleSpectrum, Starfield, Timescope,
};
pub use sim::{Bump, Water};
pub use stack::BufferSave;
pub use superscope::Superscope;
pub use text::Text;
pub use trans::{
    ChannelShift, ColorClip, ColorFade, ColorReduction, DynamicShift, FastBright, Interleave,
    Multiplier, OneTone, Scatter,
};

/// Iterate a component's raw config bytes as the little-endian `i32`s AVS
/// `load_config` reads (`GET_INT`), stopping at a trailing partial int.
pub(crate) fn cfg_ints(cfg: &[u8]) -> impl Iterator<Item = i32> + '_ {
    cfg.chunks_exact(4)
        .map(|c| i32::from_le_bytes(c.try_into().expect("chunk of 4")))
}

/// A recognised-but-unrendered component. Keeps the preset structure intact
/// while doing nothing. Sole permanent occupant: **SVP** — the original loads
/// a Sonique `.svp`/`.uvs` visualization plugin, a 32-bit x86 Windows DLL
/// called through a raw vtable. Those binaries can't run in a 64-bit process
/// on any platform and no native ports exist, so the component is out of
/// scope *by design*, not "not yet ported" — presets containing it still load
/// and render everything else.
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

/// `r_linemode` ("Set render mode") — set the global line/point blend mode and
/// line width for the draw effects that follow. Draws nothing itself. When not
/// enabled (bit 31 of the config word clear) it leaves the global untouched.
#[derive(Debug)]
pub struct SetRenderMode {
    pub enabled: bool,
    pub blend: crate::blend::Blend,
    pub line_width: u8,
}

impl Effect for SetRenderMode {
    fn name(&self) -> &str {
        "Set Render Mode"
    }
    fn render(&mut self, _f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        if self.enabled {
            fb.blend_mode = self.blend;
            fb.line_width = self.line_width;
        }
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
        Self {
            color,
            every_frame,
            on_beat,
            done: false,
        }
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
        Self {
            r: scale,
            g: scale,
            b: scale,
        }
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
        Self {
            amount: 16,
            target: 0,
        }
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
