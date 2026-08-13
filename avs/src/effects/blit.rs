//! The two blitter transforms, ported bit-exactly from the originals:
//! Roto Blitter (`r_rotblit`, id 9) — continuous rotate + zoom — and Blitter
//! Feedback (`r_blit`, id 4) — centre zoom re-blended over the image.
//!
//! Both walk the source with 16.16 fixed-point steppers and blend with the
//! truncating table math from [`crate::blend`]; the subpixel option is AVS's
//! `BLEND4` bilinear, whose truncation is part of how feedback trails decay.

use crate::blend::tab;
use crate::effect::{Effect, Frame, RenderOut};
use crate::framebuffer::Framebuffer;

/// `BLEND_AVG` on packed pixels: `a/2 + b/2`, each half floored.
#[inline]
fn avg(a: u32, b: u32) -> u32 {
    ((a >> 1) & 0x007F_7F7F) + ((b >> 1) & 0x007F_7F7F)
}

/// `BLEND4`: bilinear filter of the 2×2 block at `i` with fractional position
/// (`xp`, `yp`) in 0..=255, through the truncating blend table. The base index
/// is clamped so the `+w+1` read stays in bounds (the original reads past the
/// buffer at the extreme corner; we shift the sample one pixel instead).
fn blend4(p: &[u32], w: usize, i: usize, xp: u8, yp: u8) -> u32 {
    let i = i.min(p.len().saturating_sub(w + 2));
    let a1 = tab(255 - xp, 255 - yp);
    let a2 = tab(xp, 255 - yp);
    let a3 = tab(255 - xp, yp);
    let a4 = tab(xp, yp);
    let mut out = 0u32;
    for shift in [0u32, 8, 16] {
        let ch = |px: u32| (px >> shift) as u8;
        let t = tab(ch(p[i]), a1) as u32
            + tab(ch(p[i + 1]), a2) as u32
            + tab(ch(p[i + w]), a3) as u32
            + tab(ch(p[i + w + 1]), a4) as u32;
        out |= t << shift;
    }
    out
}

/// Roto Blitter: rotate + zoom the framebuffer, wrapping at the edges.
#[derive(Debug)]
pub struct RotoBlitter {
    /// Zoom slider (31 = 1.0; `zoom = 1 + (v-31)/31`).
    pub zoom_scale: i32,
    /// Rotation slider (32 = still; degrees/frame = `v - 32`).
    pub rot_dir: i32,
    /// 50/50-blend the result over the original.
    pub blend: bool,
    /// Reverse rotation direction on beat.
    pub beatch: bool,
    /// How slowly the direction reversal eases in (0 = instant).
    pub beatch_speed: i32,
    /// Zoom snapped to on beat (when `beatch_scale`).
    pub zoom_scale2: i32,
    /// Jump to `zoom_scale2` on beat, easing back to `zoom_scale`.
    pub beatch_scale: bool,
    /// Bilinear subpixel sampling.
    pub subpixel: bool,
    rot_rev: i32,
    rot_rev_pos: f64,
    scale_fpos: i32,
}

impl Default for RotoBlitter {
    fn default() -> Self {
        Self {
            zoom_scale: 31,
            rot_dir: 31,
            blend: false,
            beatch: false,
            beatch_speed: 0,
            zoom_scale2: 31,
            beatch_scale: false,
            subpixel: true,
            rot_rev: 1,
            rot_rev_pos: 1.0,
            scale_fpos: 31,
        }
    }
}

impl RotoBlitter {
    pub fn from_config(cfg: &[u8]) -> Self {
        let mut out = Self::default();
        let mut ints = super::cfg_ints(cfg);
        if let Some(v) = ints.next() {
            out.zoom_scale = v;
        }
        if let Some(v) = ints.next() {
            out.rot_dir = v;
        }
        if let Some(v) = ints.next() {
            out.blend = v != 0;
        }
        if let Some(v) = ints.next() {
            out.beatch = v != 0;
        }
        if let Some(v) = ints.next() {
            out.beatch_speed = v;
        }
        if let Some(v) = ints.next() {
            out.zoom_scale2 = v;
        }
        if let Some(v) = ints.next() {
            out.beatch_scale = v != 0;
        }
        // Original: a config without this field forces subpixel OFF (old
        // presets), even though a freshly created component defaults to on.
        out.subpixel = ints.next().is_some_and(|v| v != 0);
        out.scale_fpos = out.zoom_scale;
        out
    }
}

impl Effect for RotoBlitter {
    fn name(&self) -> &str {
        "Roto Blitter"
    }

    fn render(&mut self, f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let (w, h) = (fb.w, fb.h);
        if w < 2 || h < 2 {
            return RenderOut::NoSwap;
        }
        if f.is_beat && self.beatch {
            self.rot_rev = -self.rot_rev;
        }
        if !self.beatch {
            self.rot_rev = 1;
        }
        let rev = self.rot_rev as f64;
        self.rot_rev_pos +=
            (1.0 / (1.0 + self.beatch_speed as f64 * 4.0)) * (rev - self.rot_rev_pos);
        if self.rot_rev_pos > rev && self.rot_rev > 0 {
            self.rot_rev_pos = rev;
        }
        if self.rot_rev_pos < rev && self.rot_rev < 0 {
            self.rot_rev_pos = rev;
        }
        if f.is_beat && self.beatch_scale {
            self.scale_fpos = self.zoom_scale2;
        }
        let f_val = if self.zoom_scale < self.zoom_scale2 {
            let v = self.scale_fpos.max(self.zoom_scale);
            if self.scale_fpos > self.zoom_scale {
                self.scale_fpos -= 3;
            }
            v
        } else {
            let v = self.scale_fpos.min(self.zoom_scale);
            if self.scale_fpos < self.zoom_scale {
                self.scale_fpos += 3;
            }
            v
        };

        let zoom = 1.0 + (f_val - 31) as f64 / 31.0;
        let theta = (self.rot_dir - 32) as f64 * self.rot_rev_pos;
        let temp = (theta * std::f64::consts::PI / 180.0).cos() * zoom;
        let ds_dx = (temp * 65536.0) as i64;
        let dt_dy = ds_dx;
        let temp = (theta * std::f64::consts::PI / 180.0).sin() * zoom;
        let ds_dy = -((temp * 65536.0) as i64);
        let dt_dx = (temp * 65536.0) as i64;

        let (wi, hi) = (w as i64, h as i64);
        let mut sstart =
            -(((wi - 1) / 2) * ds_dx + ((hi - 1) / 2) * ds_dy) + (wi - 1) * (32768 + (1 << 20));
        let mut tstart =
            -(((wi - 1) / 2) * dt_dx + ((hi - 1) / 2) * dt_dy) + (hi - 1) * (32768 + (1 << 20));
        let ds = (wi - 1) << 16;
        let dt = (hi - 1) << 16;

        if ds_dx <= -ds || ds_dx >= ds || dt_dx <= -dt || dt_dx >= dt {
            // The original leaves fbout untouched here and swaps anyway; we
            // keep the current image instead of presenting stale scratch.
            return RenderOut::NoSwap;
        }

        let src = &fb.current;
        let dst = &mut fb.fbout;
        let mut di = 0usize;
        let (mut s, mut t) = (sstart, tstart);
        for _ in 0..h {
            if ds != 0 {
                s %= ds;
            }
            if dt != 0 {
                t %= dt;
            }
            if s < 0 {
                s += ds;
            }
            if t < 0 {
                t += dt;
            }
            for _ in 0..w {
                // Re-wrap before sampling, in the direction the steppers move.
                if dt_dx <= 0 && t < 0 {
                    t += dt;
                }
                if dt_dx > 0 && t >= dt {
                    t -= dt;
                }
                if ds_dx <= 0 && s < 0 {
                    s += ds;
                }
                if ds_dx > 0 && s >= ds {
                    s -= ds;
                }
                let i = (s >> 16) as usize + (t >> 16) as usize * w;
                let v = if self.subpixel {
                    blend4(src, w, i, (s >> 8) as u8, (t >> 8) as u8)
                } else {
                    src[i]
                };
                dst[di] = if self.blend { avg(src[di], v) } else { v };
                di += 1;
                s += ds_dx;
                t += dt_dx;
            }
            sstart += ds_dy;
            tstart += dt_dy;
            s = sstart;
            t = tstart;
        }
        RenderOut::Swap
    }
}

/// Blitter Feedback: zoom about the centre and (optionally) 50/50-blend the
/// zoomed copy back over the original — the classic feedback tunnel.
#[derive(Debug)]
pub struct BlitterFB {
    /// Zoom slider (32 = 1.0; < 32 zooms in, > 32 shrinks into a centre box).
    pub scale: i32,
    /// Zoom snapped to on beat (when `beatch`).
    pub scale2: i32,
    /// 50/50-blend the zoomed image over the original.
    pub blend: bool,
    /// Jump to `scale2` on beat, easing back to `scale`.
    pub beatch: bool,
    /// Bilinear subpixel sampling (zoom-in path only, as in the original).
    pub subpixel: bool,
    fpos: i32,
}

impl Default for BlitterFB {
    fn default() -> Self {
        Self {
            scale: 30,
            scale2: 30,
            blend: false,
            beatch: false,
            subpixel: true,
            fpos: 30,
        }
    }
}

impl BlitterFB {
    pub fn from_config(cfg: &[u8]) -> Self {
        let mut out = Self::default();
        let mut ints = super::cfg_ints(cfg);
        if let Some(v) = ints.next() {
            out.scale = v;
        }
        if let Some(v) = ints.next() {
            out.scale2 = v;
        }
        if let Some(v) = ints.next() {
            out.blend = v != 0;
        }
        if let Some(v) = ints.next() {
            out.beatch = v != 0;
        }
        // Same quirk as Roto Blitter: field missing = subpixel off.
        out.subpixel = ints.next().is_some_and(|v| v != 0);
        out.fpos = out.scale;
        out
    }

    /// Zoom in (`f_val < 32`): resample into `fbout`, then swap.
    fn blitter_normal(&self, fb: &mut Framebuffer, f_val: i64) {
        let (w, h) = (fb.w, fb.h);
        let (wi, hi) = (w as i64, h as i64);
        let ds_x = ((f_val + 32) << 16) / 64;
        let isx = ((wi << 16) - ds_x * wi) / 2;
        let mut s_y = ((hi << 16) - ds_x * hi) / 2;
        let src = &fb.current;
        let dst = &mut fb.fbout;
        let mut di = 0usize;
        for y in 0..h {
            let mut s_x = isx;
            let row = (s_y >> 16) as usize * w;
            let ypart = ((s_y >> 8) & 0xff) as u32;
            s_y += ds_x;
            if self.subpixel {
                let ypart = ((ypart * 255) >> 8) as u8;
                for _ in 0..w {
                    dst[di] = blend4(src, w, row + (s_x >> 16) as usize, (s_x >> 8) as u8, ypart);
                    di += 1;
                    s_x += ds_x;
                }
                if self.blend {
                    for x in 0..w {
                        let i = di - w + x;
                        dst[i] = avg(dst[i], src[y * w + x]);
                    }
                }
            } else {
                for x in 0..w {
                    let v = src[row + (s_x >> 16) as usize];
                    dst[di] = if self.blend {
                        avg(src[y * w + x], v)
                    } else {
                        v
                    };
                    di += 1;
                    s_x += ds_x;
                }
            }
        }
    }

    /// Zoom out (`f_val > 32`): shrink into a centred box, blending with what
    /// was there, writing back in place (via `fbout` as scratch).
    fn blitter_out(&self, fb: &mut Framebuffer, f_val: i64) {
        let (w, h) = (fb.w, fb.h);
        let (wi, hi) = (w as i64, h as i64);
        let ds_x = (f_val + 96) << 9; // ((f_val + (1<<7) - 32) << (16-7))
        let x_len = (((wi << 16) / ds_x) & !3) as usize;
        let y_len = ((hi << 16) / ds_x) as usize;
        if x_len >= w || y_len >= h || x_len == 0 {
            return;
        }
        let start_x = (w - x_len) / 2;
        let start_y = (h - y_len) / 2;
        let mut s_y = 32768i64;
        for y in 0..y_len {
            let src_row = (s_y >> 16) as usize * w;
            let dst_row = (start_y + y) * w + start_x;
            s_y += ds_x;
            let mut s_x = 32768i64;
            for x in 0..x_len {
                let v = fb.current[src_row + (s_x >> 16) as usize];
                fb.fbout[dst_row + x] = if self.blend {
                    avg(fb.current[dst_row + x], v)
                } else {
                    v
                };
                s_x += ds_x;
            }
        }
        for y in 0..y_len {
            let o = (start_y + y) * w + start_x;
            let (cur, out) = (&mut fb.current[o..o + x_len], &fb.fbout[o..o + x_len]);
            cur.copy_from_slice(out);
        }
    }
}

impl Effect for BlitterFB {
    fn name(&self) -> &str {
        "Blitter Feedback"
    }

    fn render(&mut self, f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        if fb.w < 2 || fb.h < 2 {
            return RenderOut::NoSwap;
        }
        if f.is_beat && self.beatch {
            self.fpos = self.scale2;
        }
        let f_val = if self.scale < self.scale2 {
            let v = self.fpos.max(self.scale);
            self.fpos -= 3;
            v
        } else {
            let v = self.fpos.min(self.scale);
            self.fpos += 3;
            v
        }
        .max(0);
        if f_val < 32 {
            self.blitter_normal(fb, f_val as i64);
            RenderOut::Swap
        } else if f_val > 32 {
            self.blitter_out(fb, f_val as i64);
            RenderOut::NoSwap
        } else {
            RenderOut::NoSwap
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vis_api::VisData;

    fn run(e: &mut dyn Effect, fb: &mut Framebuffer, beat: bool) {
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

    fn cfg(ints: &[i32]) -> Vec<u8> {
        ints.iter().flat_map(|i| i.to_le_bytes()).collect()
    }

    #[test]
    fn rotoblitter_parses_config() {
        let r = RotoBlitter::from_config(&cfg(&[40, 20, 1, 1, 5, 50, 1, 1]));
        assert_eq!(r.zoom_scale, 40);
        assert_eq!(r.rot_dir, 20);
        assert!(r.blend && r.beatch && r.beatch_scale && r.subpixel);
        assert_eq!(r.beatch_speed, 5);
        assert_eq!(r.zoom_scale2, 50);
        // The 8th field missing forces subpixel off (original load_config quirk).
        assert!(!RotoBlitter::from_config(&cfg(&[40, 20, 1, 0, 0, 31, 0])).subpixel);
    }

    #[test]
    fn rotoblitter_keeps_uniform_image_uniform() {
        // Nearest sampling of a uniform field is exact (and the wrap /
        // fixed-point walk must stay in bounds — this is the panic test).
        let mut fb = Framebuffer::new(31, 17);
        fb.fill(0x0060_6060);
        let mut r = RotoBlitter {
            rot_dir: 45,
            zoom_scale: 25,
            subpixel: false,
            ..RotoBlitter::default()
        };
        for _ in 0..10 {
            run(&mut r, &mut fb, false);
        }
        assert!(fb.current.iter().all(|&p| p == 0x0060_6060));
    }

    #[test]
    fn rotoblitter_subpixel_truncates_like_avs() {
        // BLEND4's table truncation loses up to ~3 per channel per pass — the
        // authentic bilinear decay (this also bounds-checks the 2×2 reads).
        let mut fb = Framebuffer::new(31, 17);
        fb.fill(0x0060_6060);
        let mut r = RotoBlitter {
            rot_dir: 45,
            zoom_scale: 25,
            subpixel: true,
            ..RotoBlitter::default()
        };
        run(&mut r, &mut fb, false);
        assert!(fb.current.iter().all(|&p| {
            let c = p & 0xff;
            (0x5C..=0x60).contains(&c) && p >> 16 == c && (p >> 8) & 0xff == c
        }));
    }

    #[test]
    fn blitterfb_zoom_in_covers_frame() {
        // Nearest path: uniform red zoomed in stays exactly uniform red.
        let mut fb = Framebuffer::new(16, 16);
        fb.fill(0x00FF_0000);
        let mut b = BlitterFB::from_config(&cfg(&[30, 30, 0, 0, 0]));
        run(&mut b, &mut fb, false);
        assert!(fb.current.iter().all(|&p| p == 0x00FF_0000));

        // Subpixel path: bilinear table truncation may shave ≤3 off a channel,
        // never brighten, and green/blue stay zero.
        let mut fb = Framebuffer::new(16, 16);
        fb.fill(0x00FF_0000);
        let mut b = BlitterFB::from_config(&cfg(&[30, 30, 0, 0, 1]));
        run(&mut b, &mut fb, false);
        assert!(
            fb.current
                .iter()
                .all(|&p| (p >> 16) >= 0xFC && p & 0xFFFF == 0)
        );
    }

    #[test]
    fn blitterfb_zoom_out_writes_centre_box_in_place() {
        let mut fb = Framebuffer::new(16, 16);
        fb.fill(0x00AA_AAAA);
        let mut b = BlitterFB::from_config(&cfg(&[48, 48, 0, 0, 0]));
        // f_val > 32 → in-place centre box; corners untouched, no swap.
        run(&mut b, &mut fb, false);
        assert!(fb.current.iter().all(|&p| p == 0x00AA_AAAA));
    }

    #[test]
    fn blitterfb_blend_feedback_decays_like_avs() {
        // 50/50 feedback with BLEND_AVG truncation: an odd channel value loses
        // its low bit against an equal source — the authentic gentle decay.
        assert_eq!(avg(0x0000_00FF, 0x0000_00FF), 0x0000_00FE);
        assert_eq!(avg(0x0000_0001, 0x0000_0001), 0);
    }
}
