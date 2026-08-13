//! `r_blur` — the Blur transform, a bit-exact port of the original's C path.
//!
//! Not a box blur: each level is a cross-shaped kernel computed on the packed
//! `0x00RRGGBB` pixel with masked shifts (`DIV_n` below), so every division
//! truncates per channel exactly like the original. The **round up** mode adds
//! the same per-channel constants AVS adds to compensate for that truncation —
//! it's what keeps feedback trails alive instead of decaying to black, and the
//! masks guarantee the add can never overflow a channel (all-white stays white).

use crate::effect::{Effect, Frame, RenderOut};
use crate::framebuffer::Framebuffer;

// Mask off the low bits of each channel that a shift would bleed into the
// channel below, then shift: `DIV_n(x)` = per-channel `x / n` truncated.
const MASK_SH1: u32 = !(((1 << 7) | (1 << 15) | (1 << 23)) << 1);
const MASK_SH2: u32 = !(((3 << 6) | (3 << 14) | (3 << 22)) << 2);
const MASK_SH3: u32 = !(((7 << 5) | (7 << 13) | (7 << 21)) << 3);
const MASK_SH4: u32 = !(((15 << 4) | (15 << 12) | (15 << 20)) << 4);

#[inline]
fn d2(x: u32) -> u32 {
    (x & MASK_SH1) >> 1
}
#[inline]
fn d4(x: u32) -> u32 {
    (x & MASK_SH2) >> 2
}
#[inline]
fn d8(x: u32) -> u32 {
    (x & MASK_SH3) >> 3
}
#[inline]
fn d16(x: u32) -> u32 {
    (x & MASK_SH4) >> 4
}

/// Blur strength — the original's `enabled` config int.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlurLevel {
    /// `enabled == 0`: effect present but off.
    Off,
    /// The default (`enabled == 1` or any other nonzero value): ½ centre +
    /// ⅛ each edge neighbour.
    Medium,
    /// `enabled == 2`: ¾ centre + ¹⁄₁₆ each edge neighbour.
    Light,
    /// `enabled == 3` ("blur more"): ¼ each edge neighbour, no centre weight.
    More,
}

impl BlurLevel {
    fn from_enabled(v: i32) -> Self {
        match v {
            0 => BlurLevel::Off,
            2 => BlurLevel::Light,
            3 => BlurLevel::More,
            _ => BlurLevel::Medium,
        }
    }
}

/// The Blur effect (builtin id 6).
#[derive(Debug)]
pub struct Blur {
    pub level: BlurLevel,
    /// Compensate the truncation loss (the original's `roundmode`).
    pub round_up: bool,
}

impl Default for Blur {
    fn default() -> Self {
        // Original constructor: enabled=1, roundmode=0.
        Self {
            level: BlurLevel::Medium,
            round_up: false,
        }
    }
}

impl Blur {
    /// Parse the on-disk config: `enabled` then `roundmode`, both optional.
    pub fn from_config(cfg: &[u8]) -> Self {
        let mut ints = super::cfg_ints(cfg);
        let enabled = ints.next().unwrap_or(1);
        let roundmode = ints.next().unwrap_or(0);
        Self {
            level: BlurLevel::from_enabled(enabled),
            round_up: roundmode != 0,
        }
    }
}

/// Per-position kernels for one blur level. `c` = centre, `h` = the one
/// horizontal neighbour an edge pixel has, `v` = the one vertical neighbour,
/// `l/r/u/d` = left/right/up/down. Adds are the round-up constants (0 when
/// rounding down); the masked shifts guarantee headroom for them. The original
/// adds them to the ignored high byte too (`0x04040404`); we keep pixels
/// canonical `0x00RRGGBB`, so the constants here are masked to 24 bits.
struct Kernel {
    corner: fn(c: u32, h: u32, v: u32) -> u32,
    hedge: fn(c: u32, l: u32, r: u32, v: u32) -> u32, // top/bottom rows
    vedge: fn(c: u32, h: u32, u: u32, d: u32) -> u32, // left/right columns
    inner: fn(c: u32, l: u32, r: u32, u: u32, d: u32) -> u32,
    corner_add: u32,
    hedge_add: u32,
    vedge_add: u32,
    inner_add: u32,
}

const MEDIUM: Kernel = Kernel {
    corner: |c, h, v| d2(c) + d4(h) + d4(v),
    hedge: |c, l, r, v| d4(c) + d4(l) + d4(r) + d4(v),
    vedge: |c, h, u, d| d4(c) + d4(h) + d4(u) + d4(d),
    inner: |c, l, r, u, d| d2(c) + d8(l) + d8(r) + d8(u) + d8(d),
    corner_add: 0x0002_0202,
    hedge_add: 0x0003_0303,
    vedge_add: 0x0003_0303,
    inner_add: 0x0004_0404,
};

const LIGHT: Kernel = Kernel {
    corner: |c, h, v| d2(c) + d4(c) + d8(h) + d8(v),
    hedge: |c, l, r, v| d2(c) + d8(c) + d8(l) + d8(r) + d8(v),
    vedge: |c, h, u, d| d2(c) + d8(c) + d8(h) + d8(u) + d8(d),
    inner: |c, l, r, u, d| d2(c) + d4(c) + d16(l) + d16(r) + d16(u) + d16(d),
    corner_add: 0x0003_0303,
    hedge_add: 0x0004_0404,
    vedge_add: 0x0004_0404,
    inner_add: 0x0005_0505,
};

const MORE: Kernel = Kernel {
    corner: |_c, h, v| d2(h) + d2(v),
    hedge: |_c, l, r, v| d4(l) + d4(r) + d2(v),
    vedge: |_c, h, u, d| d2(h) + d4(u) + d4(d),
    inner: |_c, l, r, u, d| d4(l) + d4(r) + d4(u) + d4(d),
    corner_add: 0x0001_0101,
    hedge_add: 0x0002_0202,
    vedge_add: 0x0002_0202,
    inner_add: 0x0003_0303,
};

impl Effect for Blur {
    fn name(&self) -> &str {
        "Blur"
    }

    fn render(&mut self, _f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let k = match self.level {
            BlurLevel::Off => return RenderOut::NoSwap,
            BlurLevel::Medium => &MEDIUM,
            BlurLevel::Light => &LIGHT,
            BlurLevel::More => &MORE,
        };
        let (w, h) = (fb.w, fb.h);
        if w < 2 || h < 2 {
            return RenderOut::NoSwap;
        }
        let (ca, ha, va, ia) = if self.round_up {
            (k.corner_add, k.hedge_add, k.vedge_add, k.inner_add)
        } else {
            (0, 0, 0, 0)
        };
        let src = &fb.current;
        let dst = &mut fb.fbout;
        for y in 0..h {
            let row = y * w;
            let edge_row = y == 0 || y == h - 1;
            for x in 0..w {
                let i = row + x;
                let c = src[i];
                dst[i] = if edge_row {
                    // The single vertical neighbour an edge row has.
                    let v = if y == 0 { src[i + w] } else { src[i - w] };
                    if x == 0 {
                        (k.corner)(c, src[i + 1], v) + ca
                    } else if x == w - 1 {
                        (k.corner)(c, src[i - 1], v) + ca
                    } else {
                        (k.hedge)(c, src[i - 1], src[i + 1], v) + ha
                    }
                } else if x == 0 {
                    (k.vedge)(c, src[i + 1], src[i - w], src[i + w]) + va
                } else if x == w - 1 {
                    (k.vedge)(c, src[i - 1], src[i - w], src[i + w]) + va
                } else {
                    (k.inner)(c, src[i - 1], src[i + 1], src[i - w], src[i + w]) + ia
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

    fn run(blur: &mut Blur, fb: &mut Framebuffer) {
        let data = VisData::default();
        let f = Frame {
            data: &data,
            is_beat: false,
            frame: 0,
            time: 0.0,
        };
        if blur.render(&f, fb) == RenderOut::Swap {
            fb.swap();
        }
    }

    #[test]
    fn parses_level_and_roundmode() {
        let cfg = |e: i32, r: i32| {
            let mut c = e.to_le_bytes().to_vec();
            c.extend(r.to_le_bytes());
            c
        };
        assert_eq!(Blur::from_config(&cfg(2, 1)).level, BlurLevel::Light);
        assert!(Blur::from_config(&cfg(2, 1)).round_up);
        assert_eq!(Blur::from_config(&cfg(3, 0)).level, BlurLevel::More);
        assert_eq!(Blur::from_config(&cfg(0, 0)).level, BlurLevel::Off);
        // Empty config = original constructor defaults.
        let d = Blur::from_config(&[]);
        assert_eq!(d.level, BlurLevel::Medium);
        assert!(!d.round_up);
    }

    #[test]
    fn round_up_keeps_white_white() {
        for level in [BlurLevel::Medium, BlurLevel::Light, BlurLevel::More] {
            let mut fb = Framebuffer::new(8, 8);
            fb.fill(0x00FF_FFFF);
            let mut b = Blur {
                level,
                round_up: true,
            };
            for _ in 0..10 {
                run(&mut b, &mut fb);
            }
            assert!(
                fb.current.iter().all(|&p| p == 0x00FF_FFFF),
                "{level:?} darkened white"
            );
        }
    }

    #[test]
    fn round_up_keeps_dim_trails_alive() {
        let mut fb = Framebuffer::new(8, 8);
        fb.fill(0x0001_0101);
        let mut b = Blur {
            level: BlurLevel::Medium,
            round_up: true,
        };
        for _ in 0..100 {
            run(&mut b, &mut fb);
        }
        assert!(
            fb.current.iter().all(|&p| p != 0),
            "round-up blur lost dim pixels"
        );
    }

    #[test]
    fn round_down_decays_to_black() {
        let mut fb = Framebuffer::new(8, 8);
        fb.fill(0x0005_0505);
        let mut b = Blur {
            level: BlurLevel::Medium,
            round_up: false,
        };
        for _ in 0..100 {
            run(&mut b, &mut fb);
        }
        assert!(
            fb.current.iter().all(|&p| p == 0),
            "round-down blur should truncate away"
        );
    }

    #[test]
    fn medium_kernel_matches_original_weights() {
        // Lone 128-valued pixel in the middle of a 5×5: centre keeps 1/2,
        // edge neighbours each pick up 1/8 (truncating shifts, round down).
        let mut fb = Framebuffer::new(5, 5);
        fb.current[2 * 5 + 2] = 0x0080_8080;
        let mut b = Blur {
            level: BlurLevel::Medium,
            round_up: false,
        };
        run(&mut b, &mut fb);
        assert_eq!(fb.current[2 * 5 + 2], 0x0040_4040);
        for i in [2 * 5 + 1, 2 * 5 + 3, 5 + 2, 3 * 5 + 2] {
            assert_eq!(fb.current[i], 0x0010_1010);
        }
        assert_eq!(fb.current[0], 0);
    }
}
