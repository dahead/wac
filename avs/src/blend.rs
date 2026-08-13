//! Per-pixel blend modes, ported from AVS's `r_defs.h` blending helpers. Effects
//! and the effect-list compositor combine a source pixel onto a destination
//! pixel with one of these. Channels are operated on independently.
//!
//! The arithmetic is **bit-exact** with the original — including its rounding.
//! AVS blends through `g_blendtable[i][j] = (unsigned char)((i / 255.0) * j)`
//! (`render.cpp`), i.e. a float multiply truncated toward zero, and 50/50 is
//! `a/2 + b/2` with each half floored separately. Feedback presets balance
//! against exactly this truncation (it's why trails decay the way they do), so
//! "more correct" rounding here is less correct overall.

use crate::framebuffer::unrgb;

/// AVS's `g_blendtable`, built with the original's float-then-truncate math.
/// Not the same as integer `i * j / 255`: 12 entries land just below an exact
/// integer and truncate one lower — e.g. `(147 / 255.0) * 85` is `48.99999…`,
/// so `BLEND_TABLE[147][85]` is 48 where the integer form gives 49.
static BLEND_TABLE: [[u8; 256]; 256] = {
    let mut t = [[0u8; 256]; 256];
    let mut i = 0;
    while i < 256 {
        let mut j = 0;
        while j < 256 {
            t[i][j] = ((i as f64 / 255.0) * j as f64) as u8;
            j += 1;
        }
        i += 1;
    }
    t
};

/// `g_blendtable[i][j]` — truncated `i/255 * j` (see [`BLEND_TABLE`]).
#[inline]
pub(crate) fn tab(i: u8, j: u8) -> u8 {
    BLEND_TABLE[i as usize][j as usize]
}

/// AVS blend modes (the set the effect list and most effects expose).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blend {
    /// Overwrite the destination.
    Replace,
    /// Saturating per-channel add ("additive").
    Additive,
    /// Per-channel maximum ("lightest").
    Maximum,
    /// Per-channel minimum ("darkest").
    Minimum,
    /// `BLEND_AVG`: `dst/2 + src/2`, each half floored ("50/50"). Loses the
    /// low bit of odd channels — one shade per pass, the AVS feedback decay.
    FiftyFifty,
    /// `dst - src`, clamped at 0 ("subtractive 1").
    Sub1,
    /// `src - dst`, clamped at 0 ("subtractive 2").
    Sub2,
    /// `BLEND_MUL`: per-channel `tab(dst, src)` ("multiply").
    Multiply,
    /// Bitwise XOR of the packed pixels.
    Xor,
    /// `BLEND_ADJ`: `tab(src, a) + tab(dst, 255 - a)` for an alpha `a` in
    /// `0..=255` — two separately truncated products, as in the original
    /// (this is the effect-list argument order: the alpha weights the source).
    Adjustable(u8),
}

#[inline]
fn sat_add(a: u8, b: u8) -> u8 {
    a.saturating_add(b)
}

#[inline]
fn blend_channels(mode: Blend, d: u8, s: u8) -> u8 {
    match mode {
        Blend::Replace => s,
        Blend::Additive => sat_add(d, s),
        Blend::Maximum => d.max(s),
        Blend::Minimum => d.min(s),
        Blend::FiftyFifty => (d >> 1) + (s >> 1),
        Blend::Sub1 => d.saturating_sub(s),
        Blend::Sub2 => s.saturating_sub(d),
        Blend::Multiply => tab(d, s),
        Blend::Xor => d ^ s,
        Blend::Adjustable(a) => tab(s, a) + tab(d, 255 - a),
    }
}

/// `BLEND4`: bilinear filter of the 2×2 block at `i` with fractional position
/// (`xp`, `yp`) in 0..=255, through the truncating blend table. The base index
/// is clamped so the `+w+1` read stays in bounds (the original reads past the
/// buffer at the extreme corner; we shift the sample one pixel instead).
pub(crate) fn blend4(p: &[u32], w: usize, i: usize, xp: u8, yp: u8) -> u32 {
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

/// Blend source pixel `src` onto destination `dst`, returning the result.
#[inline]
pub fn blend_pixel(mode: Blend, dst: u32, src: u32) -> u32 {
    match mode {
        Blend::Replace => src,
        Blend::Xor => (dst ^ src) & 0x00FF_FFFF,
        _ => {
            let (dr, dg, db) = unrgb(dst);
            let (sr, sg, sb) = unrgb(src);
            crate::framebuffer::rgb(
                blend_channels(mode, dr, sr),
                blend_channels(mode, dg, sg),
                blend_channels(mode, db, sb),
            )
        }
    }
}

/// Blend the whole `src` buffer onto `dst` in place (same length assumed).
pub fn blend_buffer(mode: Blend, dst: &mut [u32], src: &[u32]) {
    match mode {
        Blend::Replace => dst.copy_from_slice(&src[..dst.len()]),
        _ => {
            for (d, &s) in dst.iter_mut().zip(src.iter()) {
                *d = blend_pixel(mode, *d, s);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blendtable_matches_avs_float_truncation() {
        // The float-built table has truncation holes the integer form doesn't.
        assert_eq!(tab(147, 85), 48); // integer 147*85/255 would give 49
        assert_eq!(tab(155, 51), 30); // integer would give 31
        assert_eq!(tab(255, 200), 200);
        assert_eq!(tab(0, 200), 0);
        assert_eq!(tab(128, 255), 128);
    }

    #[test]
    fn fifty_fifty_floors_each_side() {
        // BLEND_AVG(1, 1) = 0 in AVS (0>>1 + 1>>1), not 1.
        assert_eq!(blend_pixel(Blend::FiftyFifty, 0x010101, 0x010101), 0);
        assert_eq!(blend_pixel(Blend::FiftyFifty, 0xFFFFFF, 0xFFFFFF), 0xFEFEFE);
        assert_eq!(blend_pixel(Blend::FiftyFifty, 0x000004, 0x000002), 0x000003);
    }

    #[test]
    fn adjustable_truncates_both_products() {
        // v=128, s=d=255: tab(255,128) + tab(255,127) = 128 + 127 = 255.
        assert_eq!(
            blend_pixel(Blend::Adjustable(128), 0xFFFFFF, 0xFFFFFF),
            0xFFFFFF
        );
        // v=255 keeps the source exactly; v=0 keeps the destination exactly.
        assert_eq!(
            blend_pixel(Blend::Adjustable(255), 0x123456, 0x654321),
            0x654321
        );
        assert_eq!(
            blend_pixel(Blend::Adjustable(0), 0x123456, 0x654321),
            0x123456
        );
    }
}
