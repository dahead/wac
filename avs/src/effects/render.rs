//! Audio-reactive *render* effects (they draw into the framebuffer): Starfield,
//! Dot Plane, Oscilliscope Star/Ring, Timescope, Bass Spin, Dot Grid.
//!
//! Algorithms follow the originals; per-effect numeric config (star counts,
//! speeds, colours) is defaulted where its byte layout isn't critical to the
//! look — the audio-driven motion is the faithful part.

use std::f64::consts::PI;

use vis_api::{VIS_POINTS, VisData};

use crate::blend::Blend;
use crate::effect::{Effect, Frame, RenderOut};
use crate::framebuffer::{Framebuffer, rgb};

/// Average of the low spectrum bins (bass energy), 0..1.
fn bass(data: &VisData) -> f64 {
    let n = 16;
    let mut s = 0u32;
    for i in 0..n {
        s += data.spectrum[0][i] as u32 + data.spectrum[1][i] as u32;
    }
    s as f64 / (n as f64 * 2.0 * 255.0)
}

/// Centre waveform sample at `i` (0..575), -1..1.
fn wave(data: &VisData, i: usize) -> f64 {
    let i = i.min(VIS_POINTS - 1);
    ((data.waveform[0][i] as f64 + data.waveform[1][i] as f64) * 0.5 - 128.0) / 128.0
}

struct Rng(u32);
impl Rng {
    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }
    fn unit(&mut self) -> f64 {
        (self.next() >> 8) as f64 / (1u32 << 24) as f64
    }
}

// --- Starfield (id 27) -----------------------------------------------------

struct Star {
    x: f64,
    y: f64,
    z: f64,
}

pub struct Starfield {
    stars: Vec<Star>,
    rng: Rng,
    color: u32,
    speed: f64,
}

impl std::fmt::Debug for Starfield {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Starfield").finish_non_exhaustive()
    }
}

impl Default for Starfield {
    fn default() -> Self {
        let mut rng = Rng(0x1357_9bdf);
        let stars = (0..350)
            .map(|_| Star {
                x: rng.unit() * 2.0 - 1.0,
                y: rng.unit() * 2.0 - 1.0,
                z: rng.unit() * 255.0 + 1.0,
            })
            .collect();
        Self { stars, rng, color: 0x00FF_FFFF, speed: 6.0 }
    }
}

impl Effect for Starfield {
    fn name(&self) -> &str {
        "Starfield"
    }
    fn render(&mut self, f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let (w, h) = (fb.w as f64, fb.h as f64);
        let (cx, cy) = (w * 0.5, h * 0.5);
        let scale = w.min(h) * 0.5;
        let spd = self.speed * (1.0 + bass(f.data) * 3.0);
        let (cr, cg, cb) = ((self.color >> 16) & 255, (self.color >> 8) & 255, self.color & 255);
        for s in &mut self.stars {
            s.z -= spd;
            if s.z <= 1.0 {
                s.x = self.rng.unit() * 2.0 - 1.0;
                s.y = self.rng.unit() * 2.0 - 1.0;
                s.z = 255.0;
            }
            let sx = cx + (s.x / s.z) * scale * 64.0;
            let sy = cy + (s.y / s.z) * scale * 64.0;
            let b = (1.0 - s.z / 255.0).clamp(0.0, 1.0);
            let col = rgb((cr as f64 * b) as u8, (cg as f64 * b) as u8, (cb as f64 * b) as u8);
            fb.plot(sx as i32, sy as i32, col, Blend::Additive);
        }
        RenderOut::NoSwap
    }
}

// --- Dot Plane (id 1) ------------------------------------------------------

/// A rotating 3D grid of dots whose height follows the spectrum.
pub struct DotPlane {
    angle: f64,
    heights: Vec<f64>,
}

impl std::fmt::Debug for DotPlane {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DotPlane").finish_non_exhaustive()
    }
}

const DP_GRID: usize = 32;

impl Default for DotPlane {
    fn default() -> Self {
        Self { angle: 0.0, heights: vec![0.0; DP_GRID * DP_GRID] }
    }
}

impl Effect for DotPlane {
    fn name(&self) -> &str {
        "Dot Plane"
    }
    fn render(&mut self, f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let (w, h) = (fb.w as f64, fb.h as f64);
        let (cx, cy) = (w * 0.5, h * 0.4);
        self.angle += 0.01;
        let (sa, ca) = self.angle.sin_cos();
        // shift heights inward, feed new row from the spectrum
        for r in (1..DP_GRID).rev() {
            for c in 0..DP_GRID {
                self.heights[r * DP_GRID + c] = self.heights[(r - 1) * DP_GRID + c];
            }
        }
        for c in 0..DP_GRID {
            let sidx = c * VIS_POINTS / DP_GRID;
            self.heights[c] = f.data.spectrum[0][sidx] as f64 / 255.0;
        }
        for r in 0..DP_GRID {
            for c in 0..DP_GRID {
                let gx = (c as f64 / DP_GRID as f64 - 0.5) * 2.0;
                let gz = r as f64 / DP_GRID as f64;
                let hh = self.heights[r * DP_GRID + c];
                // rotate around Y, simple perspective
                let rx = gx * ca - gz * sa;
                let rz = gx * sa + gz * ca + 1.5;
                let sx = cx + (rx / rz) * w * 0.5;
                let sy = cy + (0.4 - hh) * h * 0.5 / rz;
                let v = (hh * 255.0) as u8;
                fb.plot(sx as i32, sy as i32, rgb(v, (v as u16 * 2 / 3) as u8, 255 - v), Blend::Additive);
            }
        }
        RenderOut::NoSwap
    }
}

// --- Oscilliscope Star (id 2) ---------------------------------------------

#[derive(Debug, Default)]
pub struct OscStar {
    angle: f64,
}

impl Effect for OscStar {
    fn name(&self) -> &str {
        "Oscilliscope Star"
    }
    fn render(&mut self, f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let (w, h) = (fb.w as f64, fb.h as f64);
        let (cx, cy) = (w * 0.5, h * 0.5);
        let rad = w.min(h) * 0.5;
        self.angle += 0.02;
        let arms = 5;
        for a in 0..arms {
            let base = self.angle + a as f64 * PI * 2.0 / arms as f64;
            let mut prev: Option<(i32, i32)> = None;
            for k in 0..64 {
                let i = k * VIS_POINTS / 64;
                let v = wave(f.data, i).abs();
                let r = (k as f64 / 64.0) * rad;
                let x = cx + base.cos() * r + (base + PI / 2.0).cos() * v * rad * 0.4;
                let y = cy + base.sin() * r + (base + PI / 2.0).sin() * v * rad * 0.4;
                let (xi, yi) = (x as i32, y as i32);
                if let Some((px, py)) = prev {
                    fb.line(px, py, xi, yi, rgb(255, 200, 80), Blend::Additive);
                }
                prev = Some((xi, yi));
            }
        }
        RenderOut::NoSwap
    }
}

// --- Oscilliscope Ring (id 14) --------------------------------------------

#[derive(Debug, Default)]
pub struct OscRing;

impl Effect for OscRing {
    fn name(&self) -> &str {
        "Oscilliscope Ring"
    }
    fn render(&mut self, f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let (w, h) = (fb.w as f64, fb.h as f64);
        let (cx, cy) = (w * 0.5, h * 0.5);
        let base = w.min(h) * 0.3;
        let n = 128;
        let mut prev: Option<(i32, i32)> = None;
        for k in 0..=n {
            let a = k as f64 / n as f64 * PI * 2.0;
            let i = (k % n) * VIS_POINTS / n;
            let r = base + wave(f.data, i) * base * 0.6;
            let x = (cx + a.cos() * r) as i32;
            let y = (cy + a.sin() * r) as i32;
            if let Some((px, py)) = prev {
                fb.line(px, py, x, y, rgb(120, 220, 255), Blend::Additive);
            }
            prev = Some((x, y));
        }
        RenderOut::NoSwap
    }
}

// --- Timescope (id 39) -----------------------------------------------------

/// Scrolling spectrogram: a column of spectrum drawn each frame, scrolling left.
#[derive(Debug, Default)]
pub struct Timescope {
    col: usize,
}

impl Effect for Timescope {
    fn name(&self) -> &str {
        "Timescope"
    }
    fn render(&mut self, f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let (w, h) = (fb.w, fb.h);
        let x = self.col % w;
        for y in 0..h {
            let si = y * VIS_POINTS / h;
            let v = f.data.spectrum[0][si];
            fb.current[y * w + x] = rgb(v, (v as u16 * 3 / 4) as u8, 255 - v / 2);
        }
        self.col = (self.col + 1) % w;
        RenderOut::NoSwap
    }
}

// --- Bass Spin (id 7) ------------------------------------------------------

#[derive(Debug, Default)]
pub struct BassSpin {
    angle: f64,
}

impl Effect for BassSpin {
    fn name(&self) -> &str {
        "Bass Spin"
    }
    fn render(&mut self, f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let (w, h) = (fb.w as f64, fb.h as f64);
        let (cx, cy) = (w * 0.5, h * 0.5);
        let b = bass(f.data);
        self.angle += 0.05 + b * 0.4;
        let r = w.min(h) * 0.2 * (0.5 + b);
        for side in 0..2 {
            let dir = if side == 0 { 1.0 } else { -1.0 };
            let a = self.angle * dir;
            let pts = [
                (cx + a.cos() * r, cy + a.sin() * r),
                (cx + (a + 2.4).cos() * r, cy + (a + 2.4).sin() * r),
                (cx + (a + 4.8).cos() * r, cy + (a + 4.8).sin() * r),
            ];
            let col = if side == 0 { rgb(255, 80, 80) } else { rgb(80, 80, 255) };
            for i in 0..3 {
                let (x0, y0) = pts[i];
                let (x1, y1) = pts[(i + 1) % 3];
                fb.line(x0 as i32, y0 as i32, x1 as i32, y1 as i32, col, Blend::Additive);
            }
        }
        RenderOut::NoSwap
    }
}

// --- Dot Grid (id 17) ------------------------------------------------------

#[derive(Debug)]
pub struct DotGrid {
    spacing: usize,
    ox: f64,
    oy: f64,
}

impl Default for DotGrid {
    fn default() -> Self {
        Self { spacing: 16, ox: 0.0, oy: 0.0 }
    }
}

impl Effect for DotGrid {
    fn name(&self) -> &str {
        "Dot Grid"
    }
    fn render(&mut self, f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let (w, h) = (fb.w, fb.h);
        let sp = self.spacing.max(2);
        self.ox = (self.ox + 0.5 + bass(f.data) * 2.0) % sp as f64;
        self.oy = (self.oy + 0.3) % sp as f64;
        let mut y = self.oy as usize;
        while y < h {
            let mut x = self.ox as usize;
            while x < w {
                fb.plot(x as i32, y as i32, rgb(200, 200, 120), Blend::Additive);
                x += sp;
            }
            y += sp;
        }
        RenderOut::NoSwap
    }
}
