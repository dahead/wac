//! Low-level drawing primitives shared by render effects (points + lines into
//! the CPU framebuffer), with optional per-pixel blending.

use crate::blend::{Blend, blend_pixel};
use crate::framebuffer::Framebuffer;

impl Framebuffer {
    /// Plot a single pixel (bounds-checked), blending `color` onto it.
    #[inline]
    pub fn plot(&mut self, x: i32, y: i32, color: u32, blend: Blend) {
        if x < 0 || y < 0 || x >= self.w as i32 || y >= self.h as i32 {
            return;
        }
        let idx = y as usize * self.w + x as usize;
        self.current[idx] = blend_pixel(blend, self.current[idx], color);
    }

    /// Bresenham line from `(x0,y0)` to `(x1,y1)`.
    pub fn line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, color: u32, blend: Blend) {
        let dx = (x1 - x0).abs();
        let dy = -(y1 - y0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let sy = if y0 < y1 { 1 } else { -1 };
        let mut err = dx + dy;
        let (mut x, mut y) = (x0, y0);
        loop {
            self.plot(x, y, color, blend);
            if x == x1 && y == y1 {
                break;
            }
            let e2 = 2 * err;
            if e2 >= dy {
                err += dy;
                x += sx;
            }
            if e2 <= dx {
                err += dx;
                y += sy;
            }
        }
    }
}
