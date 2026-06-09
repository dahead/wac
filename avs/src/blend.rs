//! Per-pixel blend modes, ported from AVS's `r_defs` blending helpers. Effects
//! and the effect-list compositor combine a source pixel onto a destination
//! pixel with one of these. Channels are operated on independently.

use crate::framebuffer::unrgb;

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
    /// Average of the two ("50/50").
    FiftyFifty,
    /// `dst - src`, clamped at 0 ("subtractive 1").
    Sub1,
    /// `src - dst`, clamped at 0 ("subtractive 2").
    Sub2,
    /// Per-channel `(a * b) / 255` ("multiply").
    Multiply,
    /// Bitwise XOR of the packed pixels.
    Xor,
    /// `(src * a + dst * (255 - a)) / 255` for an alpha `a` in `0..=255`.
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
        Blend::FiftyFifty => (((d as u16) + (s as u16)) / 2) as u8,
        Blend::Sub1 => d.saturating_sub(s),
        Blend::Sub2 => s.saturating_sub(d),
        Blend::Multiply => ((d as u16 * s as u16) / 255) as u8,
        Blend::Xor => d ^ s,
        Blend::Adjustable(a) => {
            let a = a as u16;
            ((s as u16 * a + d as u16 * (255 - a)) / 255) as u8
        }
    }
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
