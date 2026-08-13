//! **Movement** (`r_trans`): a static per-pixel coordinate remap. The mapping
//! has no frame or beat state, so — like the original's `trans_tab` — it is
//! built once per framebuffer size (built-in formulas and per-pixel EEL alike)
//! and applied as a plain table lookup each frame. The per-frame, mesh-based
//! warp lives in [`super::dmove`].

use std::f64::consts::PI;

use crate::blend::{Blend, blend_pixel, blend4};
use crate::eel::{Context, Program, VarRef};
use crate::effect::{Effect, Frame, RenderOut};
use crate::framebuffer::Framebuffer;

/// Low 22 bits of a packed subpixel table entry hold the pixel offset; bits
/// 22..27 and 27..32 hold the 5-bit y/x fractions (the original's layout).
const OFFSET_MASK: i32 = (1 << 22) - 1;

/// Movement (`r_trans`): a per-pixel translation table, rebuilt only when the
/// framebuffer size changes and applied as a lookup each frame.
pub struct Movement {
    kind: MoveKind,
    blend: bool,
    subpixel: bool,
    wrap: bool,
    /// Bit 0: scatter source pixels ("source mapped translate"); bit 1:
    /// toggle bit 0 on every beat. Mutable state, exactly as in the original.
    sourcemapped: i32,
    size: (usize, usize),
    map: Vec<i32>,
    /// Whether `map` entries are subpixel-packed. Decided at build time: the
    /// config checkbox, an effect that supports it, and (as in AVS) w*h < 2^22.
    subpixel_tab: bool,
}

enum MoveKind {
    /// "none", or an index the original has no generator for: pass-through.
    Identity,
    /// 1 "slight fuzzify": per-pixel jitter, static per size like the original
    /// (the table is randomized once at build, not per frame).
    Fuzzify,
    /// 2 "shift rotate left": every row shifted by w/64 px, wrapping.
    ShiftRotate,
    /// 7 "blocky partial out": 2×2 blocks on a 4px grid pulled 7/8 to centre.
    Blocky,
    /// 3..=17 (minus the specials): fixed radial formulas in pixel space.
    Radial(i32),
    /// 18..=23 and custom (32767): EEL evaluated per pixel at table build.
    Eel(Box<EelMap>),
}

/// A compiled per-pixel EEL mapping (`d`/`r` polar or `x`/`y` rectangular).
struct EelMap {
    ctx: Context,
    /// `None` when the code failed to compile — an identity table, as in AVS.
    prog: Option<Program>,
    v_x: VarRef,
    v_y: VarRef,
    v_d: VarRef,
    v_r: VarRef,
    v_sw: VarRef,
    v_sh: VarRef,
    rect: bool,
}

impl EelMap {
    fn new(code: &str, rect: bool) -> Self {
        let mut ctx = Context::new();
        let v_x = ctx.var("x");
        let v_y = ctx.var("y");
        let v_d = ctx.var("d");
        let v_r = ctx.var("r");
        let v_sw = ctx.var("sw");
        let v_sh = ctx.var("sh");
        let prog = ctx.compile(code).ok();
        Self {
            ctx,
            prog,
            v_x,
            v_y,
            v_d,
            v_r,
            v_sw,
            v_sh,
            rect,
        }
    }
}

/// The eval-based built-ins (18..=23) as `(code, rectangular)` — the exact
/// `eval_desc` strings from `r_trans.cpp` with `$PI` inlined. The earlier
/// built-ins (3..=17) use the fixed C formulas in [`radial`] instead; their
/// editor-visible EEL strings in the original are only approximations.
#[rustfmt::skip]
const BUILTIN_EEL: &[(&str, bool)] = &[
    ("d=d*(1-(sin((r-3.14159265358979*0.5)*7)*0.03)); r=r+(cos(d*12)*0.03);", false), // 18 radial swirlies
    ("d=d*(1-(sin((r-3.14159265358979*0.5)*12)*0.05)); r=r+(cos(d*18)*0.05); d=d*(1-((d-0.4)*0.03)); r=r+((d-0.4)*0.13)", false), // 19 swill
    ("x=x+(cos(y*18)*0.02); y=y+(sin(x*14)*0.03);", true),                            // 20 gridley
    ("x=x+(cos(abs(y-0.5)*8)*0.02); y=y+(sin(abs(x-0.5)*8)*0.05); x=x*0.95; y=y*0.95;", true), // 21 grapevine
    ("y=y*(1+(sin(r+3.14159265358979/2)*0.3)); x=x*(1+(cos(r+3.14159265358979/2)*0.3)); x=x*0.995; y=y*0.995;", true), // 22 quadrant
    ("y=(r*6)/(3.14159265358979); x=d;", true),                                       // 23 6-way kaleida
];

/// `_ref3`..`_ref17`: the fixed radial built-ins, operating on pixel-space
/// polar coordinates (`d` in pixels, `max_d` = half diagonal, `r` from
/// `atan2(yd, xd)`). Returns the new `(r, d)` plus the x-offset in 1/256ths of
/// the screen width (only #14 "shifted big swirl out" uses it).
fn radial(index: i32, mut r: f64, mut d: f64, max_d: f64) -> (f64, f64, i32) {
    let mut xo = 0;
    match index {
        3 => {
            r += 0.1 - 0.2 * (d / max_d);
            d *= 0.96;
        }
        4 => {
            d *= 0.99 * (1.0 - r.sin() / 32.0);
            r += 0.03 * (d / max_d * PI * 4.0).sin();
        }
        5 => d *= 0.94 + (r * 32.0).cos() * 0.06,
        6 => {
            d *= 1.01 + (r * 4.0).cos() * 0.04;
            r += 0.03 * (d / max_d * PI * 4.0).sin();
        }
        8 => r += 0.1 * (d / max_d * PI * 5.0).sin(),
        9 => {
            let t = (d / max_d * PI).sin();
            d -= 8.0 * t * t * t * t * t;
        }
        10 => {
            let t = (d / max_d * PI).sin();
            d -= 8.0 * t * t * t * t * t;
            let t = (d / max_d * PI / 2.0).cos();
            r += 0.1 * t * t * t;
        }
        11 => d *= 0.95 + ((r * 5.0 - PI / 2.50).cos() * 0.03),
        12 => {
            r += 0.04;
            d *= 0.96 + (d / max_d * PI).cos() * 0.05;
        }
        13 => {
            let t = (d / max_d * PI).cos();
            r += 0.07 * t;
            d *= 0.98 + t * 0.10;
        }
        14 => {
            r += 0.1 - 0.2 * (d / max_d);
            d *= 0.96;
            xo = 8;
        }
        15 => d = max_d * 0.15,
        16 => r = (r * 3.0).cos(),
        17 => {
            d *= 1.0 - ((d / max_d - 0.35) * 0.5);
            r += 0.1;
        }
        _ => {}
    }
    (r, d, xo)
}

/// Truncate/wrap/clamp a target coordinate pair into a table entry, exactly as
/// the original: C `(int)` truncation toward zero, C `%` remainder, and — in
/// subpixel mode — 5-bit fractions packed above the 22-bit offset (including
/// the original's `% (w-1)` wrap quirk).
fn pack(tmp2: f64, tmp1: f64, w: i32, h: i32, wrap: bool, subpixel: bool) -> i32 {
    let mut ow = tmp2 as i32;
    let mut oh = tmp1 as i32;
    if subpixel {
        let mut xpartial = (32.0 * (tmp2 - ow as f64)) as i32;
        let mut ypartial = (32.0 * (tmp1 - oh as f64)) as i32;
        if wrap {
            ow %= w - 1;
            oh %= h - 1;
            if ow < 0 {
                ow += w - 1;
            }
            if oh < 0 {
                oh += h - 1;
            }
        } else {
            if ow < 0 {
                xpartial = 0;
                ow = 0;
            }
            if ow >= w - 1 {
                xpartial = 31;
                ow = w - 2;
            }
            if oh < 0 {
                ypartial = 0;
                oh = 0;
            }
            if oh >= h - 1 {
                ypartial = 31;
                oh = h - 2;
            }
        }
        (ow + oh * w) | (ypartial << 22) | (xpartial << 27)
    } else {
        if wrap {
            ow %= w;
            oh %= h;
            if ow < 0 {
                ow += w;
            }
            if oh < 0 {
                oh += h;
            }
        } else {
            ow = ow.clamp(0, w - 1);
            oh = oh.clamp(0, h - 1);
        }
        ow + oh * w
    }
}

/// xorshift32 — stands in for the C `rand()` that builds the fuzzify table.
/// The pattern only needs to look random; as in the original it is baked into
/// the table once per size, not re-rolled per frame.
struct Rng(u32);
impl Rng {
    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }
}

impl std::fmt::Debug for Movement {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Movement").finish_non_exhaustive()
    }
}

impl Movement {
    fn new(kind: MoveKind, blend: bool, subpixel: bool, wrap: bool, sourcemapped: i32) -> Self {
        Self {
            kind,
            blend,
            subpixel,
            wrap,
            sourcemapped,
            size: (0, 0),
            map: Vec::new(),
            subpixel_tab: false,
        }
    }

    /// Custom Movement (`effect == 32767`): one code block, run per pixel at
    /// table build, that maps `d`/`r` (polar) or `x`/`y` (rectangular).
    pub fn custom(
        code: &str,
        rect: bool,
        wrap: bool,
        subpixel: bool,
        blend: bool,
        sourcemapped: i32,
    ) -> Self {
        Self::new(
            MoveKind::Eel(Box::new(EelMap::new(code, rect))),
            blend,
            subpixel,
            wrap,
            sourcemapped,
        )
    }

    /// A built-in Movement preset by its `r_trans` effect index.
    pub fn builtin(index: i32, blend: bool, subpixel: bool, wrap: bool, sourcemapped: i32) -> Self {
        let kind = match index {
            1 => MoveKind::Fuzzify,
            2 => MoveKind::ShiftRotate,
            7 => MoveKind::Blocky,
            3..=17 => MoveKind::Radial(index),
            18..=23 => {
                let (code, rect) = BUILTIN_EEL[(index - 18) as usize];
                MoveKind::Eel(Box::new(EelMap::new(code, rect)))
            }
            _ => MoveKind::Identity,
        };
        Self::new(kind, blend, subpixel, wrap, sourcemapped)
    }

    /// (Re)generate the translation table for a `w`×`h` framebuffer.
    fn rebuild(&mut self, w: usize, h: usize, f: &Frame) {
        self.size = (w, h);
        self.map.clear();
        self.map.reserve(w * h);
        self.subpixel_tab = self.subpixel
            && w * h < (1 << 22)
            && matches!(self.kind, MoveKind::Radial(_) | MoveKind::Eel(_));
        let (wi, hi) = (w as i32, h as i32);
        match &mut self.kind {
            MoveKind::Identity => self.map.extend(0..(w * h) as i32),
            MoveKind::Fuzzify => {
                let mut rng = Rng(0x9d2c_5680);
                let n = (w * h) as i32;
                for p in 0..n {
                    let jit = p + (rng.next() % 3) as i32 - 1 + ((rng.next() % 3) as i32 - 1) * wi;
                    self.map.push(jit.clamp(0, n - 1));
                }
            }
            MoveKind::ShiftRotate => {
                let mut p = 0;
                for _y in 0..h {
                    let mut lp = wi / 64;
                    for _x in 0..w {
                        self.map.push(p + lp);
                        lp += 1;
                        if lp >= wi {
                            lp -= wi;
                        }
                    }
                    p += wi;
                }
            }
            MoveKind::Blocky => {
                for y in 0..hi {
                    for x in 0..wi {
                        let v = if (x & 2) != 0 || (y & 2) != 0 {
                            x + y * wi
                        } else {
                            let xp = wi / 2 + ((x & !1) - wi / 2) * 7 / 8;
                            let yp = hi / 2 + ((y & !1) - hi / 2) * 7 / 8;
                            xp + yp * wi
                        };
                        self.map.push(v);
                    }
                }
            }
            MoveKind::Radial(idx) => {
                let idx = *idx;
                let max_d = ((w * w + h * h) as f64 / 4.0).sqrt();
                for y in 0..hi {
                    for x in 0..wi {
                        let xd = (x - wi / 2) as f64;
                        let yd = (y - hi / 2) as f64;
                        let (r, d, xo) =
                            radial(idx, yd.atan2(xd), (xd * xd + yd * yd).sqrt(), max_d);
                        // The radial path folds +0.5 (and the #14 shift) into
                        // the coordinate before packing — even in subpixel
                        // mode, unlike the EEL path below. Original quirk.
                        let tmp1 = (hi / 2) as f64 + r.sin() * d + 0.5;
                        let tmp2 =
                            (wi / 2) as f64 + r.cos() * d + 0.5 + (xo * wi) as f64 * (1.0 / 256.0);
                        self.map
                            .push(pack(tmp2, tmp1, wi, hi, self.wrap, self.subpixel_tab));
                    }
                }
            }
            MoveKind::Eel(em) => {
                if let Some(prog) = &em.prog {
                    let w2 = (wi / 2) as f64; // integer halving, as in the original
                    let h2 = (hi / 2) as f64;
                    let (xsc, ysc) = (1.0 / w2, 1.0 / h2);
                    let max_d = ((w * w + h * h) as f64).sqrt() / 2.0;
                    let divmax_d = 1.0 / max_d;
                    em.ctx.set(em.v_sw, w as f64);
                    em.ctx.set(em.v_sh, h as f64);
                    for y in 0..hi {
                        for x in 0..wi {
                            let xd = x as f64 - w2;
                            let yd = y as f64 - h2;
                            em.ctx.set(em.v_x, xd * xsc);
                            em.ctx.set(em.v_y, yd * ysc);
                            em.ctx.set(em.v_d, (xd * xd + yd * yd).sqrt() * divmax_d);
                            em.ctx.set(em.v_r, yd.atan2(xd) + PI * 0.5);
                            em.ctx.exec(prog, f.data);
                            let (mut tmp2, mut tmp1) = if em.rect {
                                (
                                    (em.ctx.get(em.v_x) + 1.0) * w2,
                                    (em.ctx.get(em.v_y) + 1.0) * h2,
                                )
                            } else {
                                let d = em.ctx.get(em.v_d) * max_d;
                                let r = em.ctx.get(em.v_r) - PI / 2.0;
                                ((wi / 2) as f64 + r.cos() * d, (hi / 2) as f64 + r.sin() * d)
                            };
                            if !self.subpixel_tab {
                                tmp2 += 0.5;
                                tmp1 += 0.5;
                            }
                            self.map
                                .push(pack(tmp2, tmp1, wi, hi, self.wrap, self.subpixel_tab));
                        }
                    }
                } else {
                    // Compile failure: identity table (not a pass-through — a
                    // blended identity still costs the 50/50 low bit).
                    self.subpixel_tab = false;
                    self.map.extend(0..(w * h) as i32);
                }
            }
        }
    }
}

impl Effect for Movement {
    fn name(&self) -> &str {
        "Movement"
    }
    fn render(&mut self, f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        if matches!(self.kind, MoveKind::Identity) {
            return RenderOut::NoSwap;
        }
        let (w, h) = (fb.w, fb.h);
        if w < 2 || h < 2 {
            return RenderOut::NoSwap;
        }
        if self.size != (w, h) {
            self.rebuild(w, h, f);
        }
        if self.sourcemapped & 2 != 0 && f.is_beat {
            self.sourcemapped ^= 1;
        }
        let src = &fb.current;
        let dst = &mut fb.fbout;
        if self.sourcemapped & 1 != 0 {
            // Source-mapped translate: scatter each input pixel to its mapped
            // position with a lightest-pixel blend.
            if self.blend {
                dst.copy_from_slice(src);
            } else {
                dst.fill(0);
            }
            for (i, &t) in self.map.iter().enumerate() {
                let o = (t & OFFSET_MASK) as usize;
                dst[o] = blend_pixel(Blend::Maximum, dst[o], src[i]);
            }
            if self.blend {
                for (d, &s) in dst.iter_mut().zip(src.iter()) {
                    *d = blend_pixel(Blend::FiftyFifty, *d, s);
                }
            }
        } else if self.subpixel_tab {
            for (i, &t) in self.map.iter().enumerate() {
                let o = (t & OFFSET_MASK) as usize;
                let p = blend4(src, w, o, ((t >> 24) & 248) as u8, ((t >> 19) & 248) as u8);
                dst[i] = if self.blend {
                    blend_pixel(Blend::FiftyFifty, src[i], p)
                } else {
                    p
                };
            }
        } else {
            for (i, &t) in self.map.iter().enumerate() {
                let p = src[t as usize];
                dst[i] = if self.blend {
                    blend_pixel(Blend::FiftyFifty, src[i], p)
                } else {
                    p
                };
            }
        }
        RenderOut::Swap
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vis_api::VisData;

    fn run(m: &mut Movement, fb: &mut Framebuffer) {
        let data = VisData::default();
        let f = Frame {
            data: &data,
            is_beat: false,
            frame: 0,
            time: 0.0,
        };
        if m.render(&f, fb) == RenderOut::Swap {
            fb.swap();
        }
    }

    /// A gradient image where every pixel value encodes its position.
    fn gradient(fb: &mut Framebuffer) {
        for i in 0..fb.len() {
            fb.current[i] = (i as u32).wrapping_mul(2654435761) & 0x00FF_FFFF;
        }
    }

    #[test]
    fn shift_rotate_left_shifts_rows_by_w_over_64() {
        let (w, h) = (128, 4);
        let mut fb = Framebuffer::new(w, h);
        gradient(&mut fb);
        let src = fb.current.clone();
        let mut m = Movement::builtin(2, false, false, false, 0);
        run(&mut m, &mut fb);
        for y in 0..h {
            for x in 0..w {
                assert_eq!(fb.current[y * w + x], src[y * w + (x + 2) % w]);
            }
        }
    }

    #[test]
    fn blocky_partial_out_matches_avs_table() {
        let (w, h) = (8, 8);
        let mut fb = Framebuffer::new(w, h);
        gradient(&mut fb);
        let src = fb.current.clone();
        let mut m = Movement::builtin(7, false, false, false, 0);
        run(&mut m, &mut fb);
        // (0,0): xp = 4 + (0-4)*7/8 = 4 + (-3) = 1 (C truncation), same for yp.
        assert_eq!(fb.current[0], src[8 + 1]);
        // x&2 or y&2 set: identity.
        assert_eq!(fb.current[2], src[2]);
        assert_eq!(fb.current[3 * w + 5], src[3 * w + 5]);
        // (4,4) is the exact centre: stays put.
        assert_eq!(fb.current[4 * w + 4], src[4 * w + 4]);
    }

    #[test]
    fn fuzzify_is_static_across_frames() {
        let (w, h) = (16, 16);
        let mut fb1 = Framebuffer::new(w, h);
        gradient(&mut fb1);
        let mut fb2 = Framebuffer::new(w, h);
        gradient(&mut fb2);
        let mut m = Movement::builtin(1, false, false, false, 0);
        run(&mut m, &mut fb1);
        run(&mut m, &mut fb2);
        // Same table both frames (it is baked per size, not re-rolled).
        assert_eq!(fb1.current, fb2.current);
    }

    #[test]
    fn quadrant_and_kaleida_are_no_longer_identity() {
        for (idx, wrap) in [(22, false), (23, true)] {
            let (w, h) = (32, 24);
            let mut fb = Framebuffer::new(w, h);
            gradient(&mut fb);
            let src = fb.current.clone();
            let mut m = Movement::builtin(idx, false, true, wrap, 0);
            run(&mut m, &mut fb);
            assert_ne!(fb.current, src, "builtin {idx} rendered as identity");
        }
    }

    #[test]
    fn custom_polar_halves_distances() {
        // d=d*0.5 pulls every target to half its distance from centre; with
        // nearest sampling the mapping is exact integer math we can predict.
        let (w, h) = (17, 17);
        let mut fb = Framebuffer::new(w, h);
        gradient(&mut fb);
        let src = fb.current.clone();
        let mut m = Movement::custom("d=d*0.5;", false, false, false, false, 0);
        run(&mut m, &mut fb);
        // Corner (0,0): offset (-8,-8) halves to (-4,-4), +0.5 rounds to (4,4).
        assert_eq!(fb.current[0], src[4 * w + 4]);
        // Centre stays.
        assert_eq!(fb.current[8 * w + 8], src[8 * w + 8]);
    }

    #[test]
    fn compile_failure_yields_blendable_identity() {
        let (w, h) = (8, 8);
        let mut fb = Framebuffer::new(w, h);
        gradient(&mut fb);
        let src = fb.current.clone();
        let mut m = Movement::custom("this is not eel ((", false, false, false, false, 0);
        run(&mut m, &mut fb);
        assert_eq!(fb.current, src);
    }
}
