//! Simulation-style effects with persistent buffers: Water (ripple refraction)
//! and Bump (height-from-luminance lighting).

use vis_api::VisData;

use crate::effect::{Effect, Frame, RenderOut};
use crate::framebuffer::{Framebuffer, rgb, unrgb};

fn bass(data: &VisData) -> f64 {
    let mut s = 0u32;
    for i in 0..16 {
        s += data.spectrum[0][i] as u32 + data.spectrum[1][i] as u32;
    }
    s as f64 / (16.0 * 2.0 * 255.0)
}

/// Water (`r_water` / `r_waterbump`): a classic height-field ripple that
/// refracts the underlying image. Drops are seeded on beats.
pub struct Water {
    w: usize,
    h: usize,
    cur: Vec<f32>,
    prev: Vec<f32>,
    drop_on_beat: bool,
}

impl std::fmt::Debug for Water {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Water").finish_non_exhaustive()
    }
}

impl Default for Water {
    fn default() -> Self {
        Self {
            w: 0,
            h: 0,
            cur: Vec::new(),
            prev: Vec::new(),
            drop_on_beat: true,
        }
    }
}

impl Water {
    fn ensure(&mut self, w: usize, h: usize) {
        if self.w != w || self.h != h {
            self.w = w;
            self.h = h;
            self.cur = vec![0.0; w * h];
            self.prev = vec![0.0; w * h];
        }
    }

    fn drop(&mut self, cx: usize, cy: usize, radius: i32, amount: f32) {
        for dy in -radius..=radius {
            for dx in -radius..=radius {
                if dx * dx + dy * dy <= radius * radius {
                    let x = cx as i32 + dx;
                    let y = cy as i32 + dy;
                    if x >= 0 && y >= 0 && x < self.w as i32 && y < self.h as i32 {
                        self.cur[y as usize * self.w + x as usize] += amount;
                    }
                }
            }
        }
    }
}

impl Effect for Water {
    fn name(&self) -> &str {
        "Water"
    }
    fn render(&mut self, f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let (w, h) = (fb.w, fb.h);
        if w < 3 || h < 3 {
            return RenderOut::NoSwap;
        }
        self.ensure(w, h);
        if self.drop_on_beat && f.is_beat {
            self.drop(w / 2, h / 2, 6, 320.0);
        }
        // Propagate the wave: new = (neighbours average) - prev, damped.
        for y in 1..h - 1 {
            for x in 1..w - 1 {
                let i = y * w + x;
                let n = self.cur[i - 1] + self.cur[i + 1] + self.cur[i - w] + self.cur[i + w];
                let mut v = n * 0.5 - self.prev[i];
                v *= 0.96;
                self.prev[i] = v;
            }
        }
        std::mem::swap(&mut self.cur, &mut self.prev);

        // Refract: offset the source sample by the local height gradient.
        let src = &fb.current;
        let dst = &mut fb.fbout;
        for y in 1..h - 1 {
            for x in 1..w - 1 {
                let i = y * w + x;
                let dx = (self.cur[i - 1] - self.cur[i + 1]) as i32;
                let dy = (self.cur[i - w] - self.cur[i + w]) as i32;
                let sx = (x as i32 + dx).clamp(0, w as i32 - 1) as usize;
                let sy = (y as i32 + dy).clamp(0, h as i32 - 1) as usize;
                dst[i] = src[sy * w + sx];
            }
        }
        // copy the untouched border
        for x in 0..w {
            dst[x] = src[x];
            dst[(h - 1) * w + x] = src[(h - 1) * w + x];
        }
        for y in 0..h {
            dst[y * w] = src[y * w];
            dst[y * w + w - 1] = src[y * w + w - 1];
        }
        RenderOut::Swap
    }
}

/// Bump (`r_bump`): treat luminance as a height field lit by a moving light.
#[derive(Debug, Default)]
pub struct Bump {
    angle: f64,
}

impl Effect for Bump {
    fn name(&self) -> &str {
        "Bump"
    }
    fn render(&mut self, f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let (w, h) = (fb.w, fb.h);
        if w < 3 || h < 3 {
            return RenderOut::NoSwap;
        }
        self.angle += 0.03 + bass(f.data) * 0.1;
        let lx = self.angle.cos();
        let ly = self.angle.sin();
        let lum = |p: u32| -> f32 {
            let (r, g, b) = unrgb(p);
            (r as f32 * 0.3 + g as f32 * 0.59 + b as f32 * 0.11) / 255.0
        };
        let src = fb.current.clone();
        for y in 1..h - 1 {
            for x in 1..w - 1 {
                let i = y * w + x;
                let gx = lum(src[i + 1]) - lum(src[i - 1]);
                let gy = lum(src[i + w]) - lum(src[i - w]);
                let d = (gx * lx as f32 + gy * ly as f32 + 0.5).clamp(0.0, 1.0);
                let (r, g, b) = unrgb(src[i]);
                fb.current[i] = rgb(
                    (r as f32 * d) as u8,
                    (g as f32 * d) as u8,
                    (b as f32 * d) as u8,
                );
            }
        }
        RenderOut::NoSwap
    }
}
