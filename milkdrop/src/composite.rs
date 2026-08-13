//! The final composite — a port of ShowToUser_NoShaders (milkdropfs.cpp):
//! video echo (a second, zoomed/flipped copy of the frame mixed in by
//! `echo_alpha`), gamma applied as the original's repeated additive draws
//! (i.e. a straight multiply, saturating), the optional `fShader` color
//! wash, and the blend-mode post filters `brighten` (1-(1-x)²), `darken`
//! (x²), `solarize` (2x(1-x)) and `invert` (1-x), in that order.

use crate::warp::sample_bilinear;

/// Per-frame composite inputs (post-`per_frame` variable values).
#[derive(Debug, Clone, Copy)]
pub struct Params {
    pub gamma: f64,
    pub echo_alpha: f64,
    pub echo_zoom: f64,
    pub echo_orient: i32,
    pub brighten: bool,
    pub darken: bool,
    pub solarize: bool,
    pub invert: bool,
    /// `fShader` (0..1) — the per-corner hue wash. The original seeds its
    /// phases from per-session randoms; we use zeros (deterministic).
    pub shader: f64,
    pub time: f64,
}

/// Composite `src` (the un-gamma'd feedback frame) into `out`.
pub fn run(src: &[u32], out: &mut [u32], w: usize, h: usize, p: &Params) {
    let echo = p.echo_alpha > 0.001;
    let zoom = if p.echo_zoom.abs() > 1e-6 {
        p.echo_zoom
    } else {
        1.0
    };
    let orient = p.echo_orient.rem_euclid(4);
    let a = p.echo_alpha as f32;
    let gamma = p.gamma.max(0.0) as f32;

    // fShader corner colors (bottom-left, bottom-right, top-left, top-right
    // in the original's vertex order; interpolated across the screen).
    let shade: Option<[[f32; 3]; 4]> = (p.shader > 0.001).then(|| {
        let mut s = [[1.0f32; 3]; 4];
        for (i, sh) in s.iter_mut().enumerate() {
            let i = i as f64;
            sh[0] = (0.6 + 0.3 * (p.time * 30.0 * 0.0143 + 3.0 + i * 21.0).sin()) as f32;
            sh[1] = (0.6 + 0.3 * (p.time * 30.0 * 0.0107 + 1.0 + i * 13.0).sin()) as f32;
            sh[2] = (0.6 + 0.3 * (p.time * 30.0 * 0.0129 + 6.0 + i * 9.0).sin()) as f32;
            let max = sh[0].max(sh[1]).max(sh[2]);
            for k in sh.iter_mut() {
                *k /= max;
                *k = 0.5 + 0.5 * *k;
                *k = *k * p.shader as f32 + (1.0 - p.shader as f32);
            }
        }
        s
    });

    let inv_w = 1.0 / w as f32;
    let inv_h = 1.0 / h as f32;
    for py in 0..h {
        let v = (py as f32 + 0.5) * inv_h;
        for px in 0..w {
            let u = (px as f32 + 0.5) * inv_w;
            let base = src[py * w + px];
            let mut c = [
                (base >> 16 & 0xff) as f32,
                (base >> 8 & 0xff) as f32,
                (base & 0xff) as f32,
            ];
            if echo {
                // Echo layer: zoomed in by echo_zoom, flipped per orient
                // (bit 0 = horizontal, bit 1 = vertical).
                let mut ue = 0.5 + (u - 0.5) / zoom as f32;
                let mut ve = 0.5 + (v - 0.5) / zoom as f32;
                if orient % 2 == 1 {
                    ue = 1.0 - ue;
                }
                if orient >= 2 {
                    ve = 1.0 - ve;
                }
                let e = sample_bilinear(src, w, h, ue, ve, false);
                c[0] = c[0] * (1.0 - a) + (e >> 16 & 0xff) as f32 * a;
                c[1] = c[1] * (1.0 - a) + (e >> 8 & 0xff) as f32 * a;
                c[2] = c[2] * (1.0 - a) + (e & 0xff) as f32 * a;
            }
            if let Some(s) = &shade {
                // Bilinear corner interpolation (0=BL, 1=BR, 2=TL, 3=TR).
                let ty = 1.0 - v; // v=0 is the top row; corner rows are B/T.
                for (k, ch) in c.iter_mut().enumerate() {
                    let bot = s[0][k] * (1.0 - u) + s[1][k] * u;
                    let top = s[2][k] * (1.0 - u) + s[3][k] * u;
                    *ch *= top * ty + bot * (1.0 - ty);
                }
            }
            let mut o = 0u32;
            for (k, shift) in [(0usize, 16u32), (1, 8), (2, 0)] {
                let mut x = (c[k] * gamma).min(255.0) as u32;
                if p.brighten {
                    x = 255 - x;
                    x = x * x / 255;
                    x = 255 - x;
                }
                if p.darken {
                    x = x * x / 255;
                }
                if p.solarize {
                    x = (2 * (x * (255 - x)) / 255).min(255);
                }
                if p.invert {
                    x = 255 - x;
                }
                o |= x << shift;
            }
            out[py * w + px] = o;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params() -> Params {
        Params {
            gamma: 1.0,
            echo_alpha: 0.0,
            echo_zoom: 2.0,
            echo_orient: 0,
            brighten: false,
            darken: false,
            solarize: false,
            invert: false,
            shader: 0.0,
            time: 0.0,
        }
    }

    #[test]
    fn plain_gamma_passthrough_and_multiply() {
        let src = vec![0x00804020u32; 4];
        let mut out = vec![0u32; 4];
        run(&src, &mut out, 2, 2, &params());
        assert_eq!(out, src);
        run(
            &src,
            &mut out,
            2,
            2,
            &Params {
                gamma: 2.0,
                ..params()
            },
        );
        assert_eq!(out[0], 0x00FF8040);
    }

    #[test]
    fn invert_and_darken_filters() {
        let src = vec![0x00FFFFFFu32; 4];
        let mut out = vec![0u32; 4];
        run(
            &src,
            &mut out,
            2,
            2,
            &Params {
                invert: true,
                ..params()
            },
        );
        assert_eq!(out[0], 0);
        let src = vec![0x00808080u32; 4];
        run(
            &src,
            &mut out,
            2,
            2,
            &Params {
                darken: true,
                ..params()
            },
        );
        // 0x80² /255 = 0x40 (integer math).
        assert_eq!(out[0], 0x00404040);
    }

    #[test]
    fn echo_mixes_zoomed_copy() {
        // A frame that's bright only in the center 2x2: with echo_zoom=2 and
        // full echo_alpha the center brightness spreads to the whole frame.
        let (w, h) = (8usize, 8usize);
        let mut src = vec![0u32; w * h];
        for y in 3..5 {
            for x in 3..5 {
                src[y * w + x] = 0x00FFFFFF;
            }
        }
        let mut out = vec![0u32; w * h];
        run(
            &src,
            &mut out,
            w,
            h,
            &Params {
                echo_alpha: 1.0,
                echo_zoom: 4.0,
                ..params()
            },
        );
        let lit = out.iter().filter(|&&p| p != 0).count();
        let lit_src = src.iter().filter(|&&p| p != 0).count();
        assert!(lit > lit_src * 2, "echo should spread the bright center");
    }
}
