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

    /// Bresenham line from `(x0,y0)` to `(x1,y1)` at the framebuffer's current
    /// line width ([`Framebuffer::line_width`], AVS's global render mode).
    pub fn line(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, color: u32, blend: Blend) {
        self.line_w(x0, y0, x1, y1, color, blend, self.line_width);
    }

    /// [`Self::line`] with an explicit width (Superscope's EEL `linesize` can
    /// override the global). Like the original's `line()`, width is laid out
    /// along the minor axis of the line, centred (`-lw/2`).
    #[allow(clippy::too_many_arguments)]
    pub fn line_w(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, color: u32, blend: Blend, lw: u8) {
        let lw = lw.max(1) as i32;
        let dx = (x1 - x0).abs();
        let dy = -(y1 - y0).abs();
        let sx = if x0 < x1 { 1 } else { -1 };
        let sy = if y0 < y1 { 1 } else { -1 };
        // Width runs perpendicular to the major axis.
        let x_major = dx >= -dy;
        let mut err = dx + dy;
        let (mut x, mut y) = (x0, y0);
        loop {
            for o in -(lw / 2)..lw - lw / 2 {
                if x_major {
                    self.plot(x, y + o, color, blend);
                } else {
                    self.plot(x + o, y, color, blend);
                }
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn thick_line_spans_minor_axis() {
        let mut fb = Framebuffer::new(8, 8);
        // Horizontal 3-wide line through y=4: rows 3..=5 filled (centred -lw/2).
        fb.line_w(1, 4, 6, 4, 0xFF, Blend::Replace, 3);
        for y in [3, 4, 5] {
            for x in 1..=6 {
                assert_eq!(fb.current[y * 8 + x], 0xFF, "({x},{y})");
            }
        }
        assert_eq!(fb.current[2 * 8 + 3], 0);
        assert_eq!(fb.current[6 * 8 + 3], 0);
    }

    #[test]
    fn line_uses_framebuffer_width() {
        let mut fb = Framebuffer::new(8, 8);
        fb.line_width = 2;
        fb.line(0, 2, 7, 2, 0xFF, Blend::Replace);
        // Width 2 centred at -lw/2: rows 1 and 2.
        assert_eq!(fb.current[8 + 4], 0xFF);
        assert_eq!(fb.current[2 * 8 + 4], 0xFF);
        assert_eq!(fb.current[3 * 8 + 4], 0);
    }
}
