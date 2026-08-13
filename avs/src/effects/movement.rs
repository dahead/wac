//! EEL-driven coordinate warps: **Dynamic Movement** (`r_dmove`) and the custom
//! mode of **Movement** (`r_trans`). Both work the same way: a coarse grid of
//! sample points runs an EEL script that maps each output position to a source
//! position; the source image is then resampled through that mesh (bilinear),
//! producing zoom/rotate/ripple-style warps.
//!
//! The built-in (non-custom) Movement presets — the fixed formulas in the
//! Movement dropdown — are ported in [`Movement::builtin`] (a table of EEL
//! formulas run through the same mesh-warp); a few special non-EEL ones still
//! load as identity.

use crate::blend::Blend;
use crate::eel::{Context, Program, VarRef};
use crate::effect::{Effect, Frame, RenderOut};
use crate::framebuffer::Framebuffer;

/// The reusable mesh-warp engine shared by Dynamic Movement and Movement-custom.
struct MeshWarp {
    ctx: Context,
    init: Program,
    frame: Program,
    beat: Program,
    point: Program,
    init_done: bool,
    v_x: VarRef,
    v_y: VarRef,
    v_d: VarRef,
    v_r: VarRef,
    v_b: VarRef,
    v_w: VarRef,
    v_h: VarRef,
    v_alpha: VarRef,
    xres: usize,
    yres: usize,
    rect: bool,
    wrap: bool,
    subpixel: bool,
    blend: bool,
}

impl MeshWarp {
    #[allow(clippy::too_many_arguments)]
    fn new(
        point: &str,
        frame: &str,
        beat: &str,
        init: &str,
        xres: usize,
        yres: usize,
        rect: bool,
        wrap: bool,
        subpixel: bool,
        blend: bool,
    ) -> Result<Self, String> {
        let mut ctx = Context::new();
        let v_x = ctx.var("x");
        let v_y = ctx.var("y");
        let v_d = ctx.var("d");
        let v_r = ctx.var("r");
        let v_b = ctx.var("b");
        let v_w = ctx.var("w");
        let v_h = ctx.var("h");
        let v_alpha = ctx.var("alpha");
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
            v_x,
            v_y,
            v_d,
            v_r,
            v_b,
            v_w,
            v_h,
            v_alpha,
            xres: xres.clamp(2, 256),
            yres: yres.clamp(2, 256),
            rect,
            wrap,
            subpixel,
            blend,
        })
    }

    fn render(&mut self, f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let (w, h) = (fb.w, fb.h);
        if w < 2 || h < 2 {
            return RenderOut::NoSwap;
        }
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

        // Build the grid of source coordinates (in source-pixel space).
        let (nx, ny) = (self.xres + 1, self.yres + 1);
        let mut nodes = vec![(0.0f32, 0.0f32); nx * ny];
        for gy in 0..ny {
            for gx in 0..nx {
                let ox = gx as f64 / self.xres as f64; // 0..1
                let oy = gy as f64 / self.yres as f64;
                let x = ox * 2.0 - 1.0; // -1..1
                let y = oy * 2.0 - 1.0;
                self.ctx.set(self.v_x, x);
                self.ctx.set(self.v_y, y);
                self.ctx.set(self.v_d, (x * x + y * y).sqrt());
                self.ctx.set(self.v_r, x.atan2(y));
                self.ctx.set(self.v_alpha, 0.0);
                self.ctx.exec(&self.point, f.data);
                let (sxn, syn) = if self.rect {
                    (self.ctx.get(self.v_x), self.ctx.get(self.v_y))
                } else {
                    let d = self.ctx.get(self.v_d);
                    let r = self.ctx.get(self.v_r);
                    (r.sin() * d, r.cos() * d)
                };
                let sx = ((sxn + 1.0) * 0.5) * (w as f64 - 1.0);
                let sy = ((syn + 1.0) * 0.5) * (h as f64 - 1.0);
                nodes[gy * nx + gx] = (sx as f32, sy as f32);
            }
        }

        // Resample the source through the mesh into fbout.
        let src = &fb.current;
        let dst = &mut fb.fbout;
        for oy in 0..h {
            let fy = oy as f32 / h as f32 * self.yres as f32;
            let gy = (fy as usize).min(self.yres - 1);
            let ty = fy - gy as f32;
            for ox in 0..w {
                let fx = ox as f32 / w as f32 * self.xres as f32;
                let gx = (fx as usize).min(self.xres - 1);
                let tx = fx - gx as f32;
                let n00 = nodes[gy * nx + gx];
                let n10 = nodes[gy * nx + gx + 1];
                let n01 = nodes[(gy + 1) * nx + gx];
                let n11 = nodes[(gy + 1) * nx + gx + 1];
                let sx = bilerp(n00.0, n10.0, n01.0, n11.0, tx, ty);
                let sy = bilerp(n00.1, n10.1, n01.1, n11.1, tx, ty);
                let p = sample(src, w, h, sx, sy, self.wrap, self.subpixel);
                let idx = oy * w + ox;
                dst[idx] = if self.blend {
                    crate::blend::blend_pixel(Blend::FiftyFifty, src[idx], p)
                } else {
                    p
                };
            }
        }
        RenderOut::Swap
    }
}

#[inline]
fn bilerp(a: f32, b: f32, c: f32, d: f32, tx: f32, ty: f32) -> f32 {
    let top = a + (b - a) * tx;
    let bot = c + (d - c) * tx;
    top + (bot - top) * ty
}

/// Sample the source at `(sx, sy)`, wrapping or clamping, nearest or bilinear.
fn sample(src: &[u32], w: usize, h: usize, sx: f32, sy: f32, wrap: bool, subpixel: bool) -> u32 {
    let coord = |v: f32, max: usize| -> f32 {
        if wrap {
            v.rem_euclid(max as f32)
        } else {
            v.clamp(0.0, max as f32 - 1.0)
        }
    };
    let sx = coord(sx, w);
    let sy = coord(sy, h);
    if !subpixel {
        let x = (sx as usize).min(w - 1);
        let y = (sy as usize).min(h - 1);
        return src[y * w + x];
    }
    let x0 = sx as usize % w;
    let y0 = sy as usize % h;
    let x1 = (x0 + 1) % w;
    let y1 = (y0 + 1) % h;
    let tx = sx.fract();
    let ty = sy.fract();
    let lerp_px = |a: u32, b: u32, t: f32| -> (f32, f32, f32) {
        let (ar, ag, ab) = (
            (a >> 16 & 255) as f32,
            (a >> 8 & 255) as f32,
            (a & 255) as f32,
        );
        let (br, bg, bb) = (
            (b >> 16 & 255) as f32,
            (b >> 8 & 255) as f32,
            (b & 255) as f32,
        );
        (ar + (br - ar) * t, ag + (bg - ag) * t, ab + (bb - ab) * t)
    };
    let top = lerp_px(src[y0 * w + x0], src[y0 * w + x1], tx);
    let bot = lerp_px(src[y1 * w + x0], src[y1 * w + x1], tx);
    let r = (top.0 + (bot.0 - top.0) * ty) as u32;
    let g = (top.1 + (bot.1 - top.1) * ty) as u32;
    let b = (top.2 + (bot.2 - top.2) * ty) as u32;
    r << 16 | g << 8 | b
}

/// Dynamic Movement (`r_dmove`).
pub struct DynamicMovement(MeshWarp);

impl std::fmt::Debug for DynamicMovement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DynamicMovement").finish_non_exhaustive()
    }
}

impl DynamicMovement {
    #[allow(clippy::too_many_arguments)]
    pub fn from_config(
        point: &str,
        frame: &str,
        beat: &str,
        init: &str,
        subpixel: bool,
        rect: bool,
        xres: usize,
        yres: usize,
        blend: bool,
        wrap: bool,
        nomove: bool,
    ) -> Result<Self, String> {
        // `nomove` means the script only animates buffers, not the image: treat
        // as an identity point script so the warp is a no-op pass-through.
        let pt = if nomove { "" } else { point };
        Ok(Self(MeshWarp::new(
            pt, frame, beat, init, xres, yres, rect, wrap, subpixel, blend,
        )?))
    }
}

impl Effect for DynamicMovement {
    fn name(&self) -> &str {
        "Dynamic Movement"
    }
    fn render(&mut self, f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        self.0.render(f, fb)
    }
}

/// Movement (`r_trans`) — custom-EEL mode plus the built-in preset formulas
/// (see [`Movement::builtin`]); unmodelled special effects render as identity.
pub struct Movement(Option<MeshWarp>);

impl std::fmt::Debug for Movement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Movement").finish_non_exhaustive()
    }
}

impl Movement {
    /// Custom Movement (`effect == 32767`): one code block that sets `d`/`r`
    /// (polar) or `x`/`y` (rectangular) from the output position.
    pub fn custom(code: &str, rect: bool, wrap: bool, subpixel: bool, blend: bool) -> Self {
        match MeshWarp::new("", "", "", "", 16, 16, rect, wrap, subpixel, blend).and_then(
            |mut m| {
                m.point = m.ctx.compile(code)?;
                Ok(m)
            },
        ) {
            Ok(m) => Self(Some(m)),
            Err(_) => Self(None),
        }
    }

    /// A built-in Movement preset that we render as identity (the few special,
    /// non-EEL effects, or an out-of-range index).
    pub fn builtin_identity() -> Self {
        Self(None)
    }

    /// A built-in Movement preset by its `r_trans` effect index. The built-ins
    /// are fixed EEL formulas (polar `d`/`r` or rectangular `x`/`y`); we run them
    /// through the same mesh-warp as custom Movement. A handful of special,
    /// non-EEL effects (slight fuzzify, blocky partial out, quadrant, kaleida)
    /// fall back to identity.
    pub fn builtin(index: i32) -> Self {
        match BUILTIN_MOVES.get(index as usize) {
            Some(&(code, rect, wrap)) if !code.is_empty() => {
                Self::custom(code, rect, wrap, true, false)
            }
            _ => Self::builtin_identity(),
        }
    }
}

/// The `r_trans` built-in Movement table, in AVS effect-index order:
/// `(eel_code, rectangular, wrap)`. `$PI` is inlined and AVS's `sw`/`sh` (screen
/// size in px) map to our `w`/`h`. Empty code = identity / special-cased.
#[rustfmt::skip]
const BUILTIN_MOVES: &[(&str, bool, bool)] = &[
    ("", false, false),                                                                   // 0 none
    ("", false, false),                                                                   // 1 slight fuzzify (special)
    ("x=x+1.0/32.0", true, true),                                                         // 2 shift rotate left
    ("r=r+(0.1-(0.2*d)); d=d*0.96", false, false),                                        // 3 big swirl out
    ("d=d*(0.99*(1.0-sin(r-3.14159265*0.5)/32.0)); r=r+(0.03*sin(d*3.14159265*4))", false, false), // 4 medium swirl
    ("d=d*(0.94+(cos((r-3.14159265*0.5)*32.0)*0.06))", false, false),                     // 5 sunburst inwards
    ("d=d*(1.01+(cos((r-3.14159265*0.5)*4)*0.04)); r=r+(0.03*sin(d*3.14159265*4))", false, false), // 6 swirl to center
    ("", false, false),                                                                   // 7 blocky partial out (special)
    ("r=r+(0.1*sin(d*3.14159265*5))", false, false),                                      // 8 swirling both ways
    ("t=sin(d*3.14159265); d=d-(8*t*t*t*t*t)/sqrt(w*w+h*h)", false, false),                // 9 bubbling outward
    ("t=sin(d*3.14159265); d=d-(8*t*t*t*t*t)/sqrt(w*w+h*h); t=cos(d*3.14159265/2.0); r=r+0.1*t*t*t", false, false), // 10 bubbling+swirl
    ("d=d*(0.95+(cos(((r-3.14159265*0.5)*5.0)-(3.14159265/2.50))*0.03))", false, false),  // 11 5 pointed distro
    ("r=r+0.04; d=d*(0.96+cos(d*3.14159265)*0.05)", false, false),                        // 12 tunneling
    ("t=cos(d*3.14159265); r=r+(0.07*t); d=d*(0.98+t*0.10)", false, false),               // 13 bleedin'
    ("r=r+0.1-0.2*d; d=d*0.96", false, false),                                            // 14 shifted big swirl out
    ("d=0.15", false, false),                                                             // 15 psychotic beaming outward
    ("r=cos(r*3)", false, false),                                                         // 16 cosine radial 3-way
    ("d=d*(1-((d-.35)*.5)); r=r+.1", false, false),                                       // 17 spinny tube
    ("d=d*(1-(sin((r-3.14159265*0.5)*7)*0.03)); r=r+(cos(d*12)*0.03)", false, false),      // 18 radial swirlies
    ("d=d*(1-(sin((r-3.14159265*0.5)*12)*0.05)); r=r+(cos(d*18)*0.05); d=d*(1-((d-.4)*.03)); r=r+((d-.4)*.13)", false, false), // 19 swill
    ("x=x+(cos(y*3.14159265*4)*0.0125); y=y+(sin(x*3.14159265*4)*0.0125)", true, true),    // 20 gridley
    ("x=x+(cos(abs(y)*3.14159265*4)*0.0125); y=y+(sin(abs(x)*3.14159265*4)*0.0125); x=x+cos(r)*0.05; y=y+sin(r)*0.05", true, true), // 21 grapevine
    ("", true, true),                                                                     // 22 quadrant (special)
    ("", true, true),                                                                     // 23 6-way kaleida (special)
];

impl Effect for Movement {
    fn name(&self) -> &str {
        "Movement"
    }
    fn render(&mut self, f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        match &mut self.0 {
            Some(m) => m.render(f, fb),
            None => RenderOut::NoSwap,
        }
    }
}
