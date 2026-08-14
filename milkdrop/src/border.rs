//! Outer/inner borders and the `darken_center` diamond (the tail of the
//! original's DrawSprites stage). Moved out of `wave.rs` for size only.

use crate::draw::DrawList;

/// Outer + inner borders: `ob_size`/`ib_size` are fractions of the half-width,
/// drawn as concentric rectangular rings (outer at the very edge).
#[derive(Debug, Clone, Copy)]
pub struct Borders {
    pub ob_size: f64,
    pub ob_rgba: (f64, f64, f64, f64),
    pub ib_size: f64,
    pub ib_rgba: (f64, f64, f64, f64),
}

/// The `darken_center` diamond (DrawSprites in the original): a small black
/// alpha-gradient fan at screen center, alpha 3/32 fading to 0 over a 0.05
/// half-size (aspect-scaled on x).
pub fn draw_darken_center(list: &mut DrawList) {
    list.darken_center();
}

pub fn draw_borders(list: &mut DrawList, w: usize, h: usize, b: &Borders) {
    let mut ring = |off: i32, thick: i32, rgba: (f64, f64, f64, f64)| {
        if thick <= 0 || rgba.3 <= 0.0 {
            return;
        }
        let c = ((rgba.0.clamp(0.0, 1.0) * 255.0) as u32) << 16
            | ((rgba.1.clamp(0.0, 1.0) * 255.0) as u32) << 8
            | (rgba.2.clamp(0.0, 1.0) * 255.0) as u32;
        let (wi, hi) = (w as i32, h as i32);
        list.rect(off, off, wi - off, off + thick, c, rgba.3);
        list.rect(off, hi - off - thick, wi - off, hi - off, c, rgba.3);
        list.rect(off, off + thick, off + thick, hi - off - thick, c, rgba.3);
        list.rect(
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
    ring(0, ob, b.ob_rgba);
    ring(ob, ib, b.ib_rgba);
}
