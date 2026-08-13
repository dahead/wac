//! **Dynamic Distance Modifier** (`r_ddm`): a radial warp. An EEL "point"
//! script maps normalized distance `d` once per distance unit per frame into
//! an 8.8 fixed-point scale table; every pixel is then remapped through that
//! table, its distance found with the original's table-driven integer square
//! root (whose banding is part of the look). Frame/beat/init scripts drive the
//! animation state, exactly like Dynamic Movement's — but the per-pixel work
//! here is pure integer math, so the table is the only EEL cost per frame.

use crate::blend::{Blend, blend_pixel, blend4};
use crate::eel::{Context, Program, VarRef};
use crate::effect::{Effect, Frame, RenderOut};
use crate::framebuffer::Framebuffer;

/// The original's `sq_table` — square roots of the top byte, factored.
#[rustfmt::skip]
static SQ_TABLE: [u8; 256] = [
    0, 16, 22, 27, 32, 35, 39, 42, 45, 48, 50, 53, 55, 57, 59, 61,
    64, 65, 67, 69, 71, 73, 75, 76, 78, 80, 81, 83, 84, 86, 87, 89,
    90, 91, 93, 94, 96, 97, 98, 99, 101, 102, 103, 104, 106, 107, 108, 109,
    110, 112, 113, 114, 115, 116, 117, 118, 119, 120, 121, 122, 123, 124, 125, 126,
    128, 128, 129, 130, 131, 132, 133, 134, 135, 136, 137, 138, 139, 140, 141, 142,
    143, 144, 144, 145, 146, 147, 148, 149, 150, 150, 151, 152, 153, 154, 155, 155,
    156, 157, 158, 159, 160, 160, 161, 162, 163, 163, 164, 165, 166, 167, 167, 168,
    169, 170, 170, 171, 172, 173, 173, 174, 175, 176, 176, 177, 178, 178, 179, 180,
    181, 181, 182, 183, 183, 184, 185, 185, 186, 187, 187, 188, 189, 189, 190, 191,
    192, 192, 193, 193, 194, 195, 195, 196, 197, 197, 198, 199, 199, 200, 201, 201,
    202, 203, 203, 204, 204, 205, 206, 206, 207, 208, 208, 209, 209, 210, 211, 211,
    212, 212, 213, 214, 214, 215, 215, 216, 217, 217, 218, 218, 219, 219, 220, 221,
    221, 222, 222, 223, 224, 224, 225, 225, 226, 226, 227, 227, 228, 229, 229, 230,
    230, 231, 231, 232, 232, 233, 234, 234, 235, 235, 236, 236, 237, 237, 238, 238,
    239, 240, 240, 241, 241, 242, 242, 243, 243, 244, 244, 245, 245, 246, 246, 247,
    247, 248, 248, 249, 249, 250, 250, 251, 251, 252, 252, 253, 253, 254, 254, 255,
];

/// The original's `isqrt`: an integer square root that reads [`SQ_TABLE`] on
/// the 7–8 most significant bits and scales by a power of two. Ported branch
/// for branch — its approximation error is why `m_tab` carries 32 spare
/// entries, and "more correct" rounding would move the banding.
fn isqrt(n: u32) -> u32 {
    let t = |i: u32| SQ_TABLE[i as usize] as u32;
    if n >= 0x10000 {
        if n >= 0x100_0000 {
            if n >= 0x1000_0000 {
                if n >= 0x4000_0000 {
                    t(n >> 24) << 8
                } else {
                    t(n >> 22) << 7
                }
            } else if n >= 0x400_0000 {
                t(n >> 20) << 6
            } else {
                t(n >> 18) << 5
            }
        } else if n >= 0x10_0000 {
            if n >= 0x40_0000 {
                t(n >> 16) << 4
            } else {
                t(n >> 14) << 3
            }
        } else if n >= 0x4_0000 {
            t(n >> 12) << 2
        } else {
            t(n >> 10) << 1
        }
    } else if n >= 0x100 {
        if n >= 0x1000 {
            if n >= 0x4000 {
                t(n >> 8)
            } else {
                t(n >> 6) >> 1
            }
        } else if n >= 0x400 {
            t(n >> 4) >> 2
        } else {
            t(n >> 2) >> 3
        }
    } else if n >= 0x10 {
        if n >= 0x40 { t(n) >> 4 } else { t(n << 2) << 5 }
    } else if n >= 0x4 {
        t(n >> 4) << 6
    } else {
        t(n >> 6) << 7
    }
}

/// Dynamic Distance Modifier (`r_ddm`).
pub struct DynamicDistanceModifier {
    ctx: Context,
    /// The per-distance script. `None` (empty/uncompilable, like the
    /// original's null codehandle) zeroes the table — every pixel then reads
    /// the centre pixel.
    point: Option<Program>,
    frame: Option<Program>,
    beat: Option<Program>,
    init: Option<Program>,
    inited: bool,
    v_d: VarRef,
    v_b: VarRef,
    pub blend: bool,
    pub subpixel: bool,
    tab: Vec<i32>,
}

impl std::fmt::Debug for DynamicDistanceModifier {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DynamicDistanceModifier")
            .finish_non_exhaustive()
    }
}

impl DynamicDistanceModifier {
    pub fn from_config(
        point: &str,
        frame: &str,
        beat: &str,
        init: &str,
        blend: bool,
        subpixel: bool,
    ) -> Self {
        let mut ctx = Context::new();
        let v_d = ctx.var("d");
        let v_b = ctx.var("b");
        let compile = |ctx: &mut Context, s: &str| {
            if s.trim().is_empty() {
                None
            } else {
                ctx.compile(s).ok()
            }
        };
        let point = compile(&mut ctx, point);
        let frame = compile(&mut ctx, frame);
        let beat = compile(&mut ctx, beat);
        let init = compile(&mut ctx, init);
        Self {
            ctx,
            point,
            frame,
            beat,
            init,
            inited: false,
            v_d,
            v_b,
            blend,
            subpixel,
            tab: Vec::new(),
        }
    }
}

impl Effect for DynamicDistanceModifier {
    fn name(&self) -> &str {
        "Dynamic Distance Modifier"
    }

    fn render(&mut self, f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let (w, h) = (fb.w, fb.h);
        if w < 2 || h < 2 {
            return RenderOut::NoSwap;
        }
        let max_d = ((w * w + h * h) as f64 / 4.0).sqrt();
        let imax_d = (((max_d + 32.9) as i32).max(33)) as usize;

        self.ctx.set(self.v_b, if f.is_beat { 1.0 } else { 0.0 });
        if let Some(p) = &self.init
            && !self.inited
        {
            self.ctx.exec(p, f.data);
            self.inited = true;
        }
        if let Some(p) = &self.frame {
            self.ctx.exec(p, f.data);
        }
        if f.is_beat
            && let Some(p) = &self.beat
        {
            self.ctx.exec(p, f.data);
        }

        // Rebuild the distance table every frame (this is the dynamic part):
        // tab[dist] = d_new/d_old as 8.8 fixed point, replicated into the last
        // 32 entries (isqrt's overshoot headroom).
        self.tab.resize(imax_d, 0);
        if let Some(p) = &self.point {
            for x in 0..imax_d - 32 {
                self.ctx.set(self.v_d, x as f64 / (max_d - 1.0));
                self.ctx.exec(p, f.data);
                self.tab[x] = (self.ctx.get(self.v_d) * 256.0 * max_d / (x as f64 + 1.0)) as i32;
            }
            for x in imax_d - 32..imax_d {
                self.tab[x] = self.tab[x - 1];
            }
        } else {
            self.tab.fill(0);
        }

        let (wi, hi) = (w as i32, h as i32);
        let (w2, h2) = (wi / 2, hi / 2);
        let src = &fb.current;
        let dst = &mut fb.fbout;
        let mut i = 0usize;
        for y in 0..hi {
            let ty = y - h2;
            // x2 tracks (px-w2)^2 + ty^2 (plus the original's +w2-px+256 slack)
            // incrementally; the +256 keeps it positive, and the headroom is
            // absorbed by the replicated table tail.
            let mut x2 = w2 * w2 + w2 + ty * ty + 256;
            let mut dx2 = -2 * w2;
            let yysc = ty;
            let mut xxsc = -w2;
            for _ in 0..wi {
                let qd = self.tab[(isqrt(x2 as u32) as usize).min(imax_d - 1)];
                x2 += dx2;
                dx2 += 2;
                let p = if self.subpixel {
                    let xpart = qd.wrapping_mul(xxsc).wrapping_add(128);
                    let ypart = qd.wrapping_mul(yysc).wrapping_add(128);
                    let ow = (w2 + (xpart >> 8)).clamp(0, wi - 2);
                    let oh = (h2 + (ypart >> 8)).clamp(0, hi - 2);
                    xxsc += 1;
                    blend4(
                        src,
                        w,
                        (ow + oh * wi) as usize,
                        (xpart & 0xff) as u8,
                        (ypart & 0xff) as u8,
                    )
                } else {
                    let ow = (w2 + (qd.wrapping_mul(xxsc).wrapping_add(128) >> 8)).clamp(0, wi - 1);
                    let oh = (h2 + (qd.wrapping_mul(yysc).wrapping_add(128) >> 8)).clamp(0, hi - 1);
                    xxsc += 1;
                    src[(ow + oh * wi) as usize]
                };
                dst[i] = if self.blend {
                    blend_pixel(Blend::FiftyFifty, p, src[i])
                } else {
                    p
                };
                i += 1;
            }
        }
        RenderOut::Swap
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vis_api::VisData;

    fn run(e: &mut DynamicDistanceModifier, fb: &mut Framebuffer, beat: bool) {
        let data = VisData::default();
        let f = Frame {
            data: &data,
            is_beat: beat,
            frame: 0,
            time: 0.0,
        };
        if e.render(&f, fb) == RenderOut::Swap {
            fb.swap();
        }
    }

    fn gradient(fb: &mut Framebuffer) {
        for i in 0..fb.len() {
            fb.current[i] = (i as u32).wrapping_mul(2654435761) & 0x00FF_FFFF;
        }
    }

    #[test]
    fn isqrt_tracks_sqrt_in_operating_range() {
        // x2 always carries +256, so the effect only queries n >= 256; there
        // the table approximation stays within a few percent.
        for n in [256u32, 1000, 4096, 65536, 123456, 1 << 20, 1 << 22] {
            let exact = (n as f64).sqrt();
            let got = isqrt(n) as f64;
            assert!(
                (got - exact).abs() <= exact * 0.03 + 2.0,
                "isqrt({n}) = {got}, sqrt = {exact}"
            );
        }
        // Exact powers hit the table dead on.
        assert_eq!(isqrt(0x4000), 128);
        assert_eq!(isqrt(0x10000), 256);
    }

    #[test]
    fn empty_point_script_collapses_to_centre_pixel() {
        // Null point code zeroes the table; every pixel then reads (w/2, h/2).
        let (w, h) = (32, 24);
        let mut fb = Framebuffer::new(w, h);
        gradient(&mut fb);
        let centre = fb.current[(h / 2) * w + w / 2];
        let mut e = DynamicDistanceModifier::from_config("", "", "", "", false, false);
        run(&mut e, &mut fb, false);
        assert!(fb.current.iter().all(|&p| p == centre));
    }

    #[test]
    fn default_preset_scripts_animate_without_panic() {
        // The original's constructor defaults: a sigmoid pulse driven by t/u.
        let mut e = DynamicDistanceModifier::from_config(
            "d=d-sigmoid((t-50)/100,2)",
            "t=t+u;t=min(100,t);t=max(0,t);u=if(equal(t,100),-1,u);u=if(equal(t,0),1,u)",
            "",
            "u=1;t=0",
            false,
            true,
        );
        let (w, h) = (48, 36);
        let mut fb = Framebuffer::new(w, h);
        gradient(&mut fb);
        let before = fb.current.clone();
        for _ in 0..10 {
            run(&mut e, &mut fb, false);
        }
        assert_ne!(fb.current, before);
    }
}
