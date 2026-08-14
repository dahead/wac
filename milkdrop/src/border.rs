//! Outer/inner borders and the `darken_center` diamond (the tail of the
//! original's DrawSprites stage). Moved out of `wave.rs` for size only.

use crate::wave::blend;

/// Outer + inner borders: `ob_size`/`ib_size` are fractions of the half-width,
/// drawn as concentric rectangular rings (outer at the very edge).
#[derive(Debug, Clone, Copy)]
pub struct Borders {
    pub ob_size: f64,
    pub ob_rgba: (f64, f64, f64, f64),
    pub ib_size: f64,
    pub ib_rgba: (f64, f64, f64, f64),
}

#[allow(clippy::too_many_arguments)]
fn fill_rect(
    fb: &mut [u32],
    w: usize,
    h: usize,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    c: u32,
    a: f64,
) {
    for y in y0.max(0)..y1.min(h as i32) {
        for x in x0.max(0)..x1.min(w as i32) {
            blend(&mut fb[y as usize * w + x as usize], c, a, false);
        }
    }
}

/// The `darken_center` diamond (DrawSprites in the original): a small black
/// alpha-gradient fan at screen center, alpha 3/32 fading to 0 over a 0.05
/// half-size (aspect-scaled on x).
pub fn draw_darken_center(fb: &mut [u32], w: usize, h: usize) {
    let aspy = if w >= h { h as f64 / w as f64 } else { 1.0 };
    let rx = 0.05 * aspy * w as f64 * 0.5;
    let ry = 0.05 * h as f64 * 0.5;
    let (cx, cy) = (w as f64 * 0.5, h as f64 * 0.5);
    let y0 = (cy - ry).floor().max(0.0) as usize;
    let y1 = ((cy + ry).ceil() as usize).min(h);
    let x0 = (cx - rx).floor().max(0.0) as usize;
    let x1 = ((cx + rx).ceil() as usize).min(w);
    for py in y0..y1 {
        for px in x0..x1 {
            // Linear fan interpolation == 1 - L1 distance fraction.
            let t = 1.0 - ((px as f64 + 0.5 - cx).abs() / rx + (py as f64 + 0.5 - cy).abs() / ry);
            if t > 0.0 {
                blend(&mut fb[py * w + px], 0, t * 3.0 / 32.0, false);
            }
        }
    }
}

pub fn draw_borders(fb: &mut [u32], w: usize, h: usize, b: &Borders) {
    let ring = |fb: &mut [u32], off: i32, thick: i32, rgba: (f64, f64, f64, f64)| {
        if thick <= 0 || rgba.3 <= 0.0 {
            return;
        }
        let c = ((rgba.0.clamp(0.0, 1.0) * 255.0) as u32) << 16
            | ((rgba.1.clamp(0.0, 1.0) * 255.0) as u32) << 8
            | (rgba.2.clamp(0.0, 1.0) * 255.0) as u32;
        let (wi, hi) = (w as i32, h as i32);
        fill_rect(fb, w, h, off, off, wi - off, off + thick, c, rgba.3);
        fill_rect(
            fb,
            w,
            h,
            off,
            hi - off - thick,
            wi - off,
            hi - off,
            c,
            rgba.3,
        );
        fill_rect(
            fb,
            w,
            h,
            off,
            off + thick,
            off + thick,
            hi - off - thick,
            c,
            rgba.3,
        );
        fill_rect(
            fb,
            w,
            h,
            wi - off - thick,
            off + thick,
            wi - off,
            hi - off - thick,
            c,
            rgba.3,
        );
    };
    let half = (w.min(h) / 2) as f64;
    let ob = (b.ob_size.clamp(0.0, 0.5) * half) as i32;
    let ib = (b.ib_size.clamp(0.0, 0.5) * half) as i32;
    ring(fb, 0, ob, b.ob_rgba);
    ring(fb, ob, ib, b.ib_rgba);
}
