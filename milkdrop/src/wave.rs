//! Waveform and border drawing on top of the warped frame. Implements the
//! basic MilkDrop wave modes on the CPU framebuffer; the remaining modes fall
//! back to the closest implemented shape for now.

use vis_api::{VIS_POINTS, VisData};

/// Everything the wave renderer needs, read out of the per-frame variables.
#[derive(Debug, Clone, Copy)]
pub struct WaveParams {
    pub mode: i32,
    pub x: f64,
    /// Note: MilkDrop's `wave_y` is bottom-referenced; the engine flips it.
    pub y: f64,
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
    pub mystery: f64,
    pub dots: bool,
    pub thick: bool,
    pub additive: bool,
    /// `fWaveScale` (config scalar, not script-writable).
    pub scale: f64,
}

/// Blend one pixel: additive saturating add, or alpha-over.
pub(crate) fn blend(dst: &mut u32, color: u32, alpha: f64, additive: bool) {
    let a = (alpha.clamp(0.0, 1.0) * 256.0) as u32;
    let mut out = 0u32;
    for shift in [16, 8, 0] {
        let d = (*dst >> shift) & 0xff;
        let s = (((color >> shift) & 0xff) * a) >> 8;
        let c = if additive {
            (d + s).min(255)
        } else {
            d + s - ((d * a) >> 8)
        };
        out |= c.min(255) << shift;
    }
    *dst = out;
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn plot(
    fb: &mut [u32],
    w: usize,
    h: usize,
    x: i32,
    y: i32,
    color: u32,
    a: f64,
    add: bool,
) {
    if x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h {
        blend(&mut fb[y as usize * w + x as usize], color, a, add);
    }
}

/// Bresenham line with optional 2px thickness.
#[allow(clippy::too_many_arguments)]
pub(crate) fn line(
    fb: &mut [u32],
    w: usize,
    h: usize,
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
    color: u32,
    a: f64,
    add: bool,
    thick: bool,
) {
    let dx = (x1 - x0).abs();
    let dy = -(y1 - y0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    let (mut x, mut y) = (x0, y0);
    loop {
        plot(fb, w, h, x, y, color, a, add);
        if thick {
            plot(fb, w, h, x + 1, y, color, a, add);
            plot(fb, w, h, x, y + 1, color, a, add);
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

/// Centre-channel waveform sample in `-1..1` at buffer position `i` of `n`.
fn wave_sample(data: &VisData, i: usize, n: usize) -> f64 {
    let si = i * (VIS_POINTS - 1) / n.max(1);
    let s = (data.waveform[0][si] as f64 + data.waveform[1][si] as f64) * 0.5;
    (s - 128.0) / 128.0
}

/// Draw the waveform into `fb`.
pub fn draw(fb: &mut [u32], w: usize, h: usize, data: &VisData, p: &WaveParams) {
    let color = ((p.r.clamp(0.0, 1.0) * 255.0) as u32) << 16
        | ((p.g.clamp(0.0, 1.0) * 255.0) as u32) << 8
        | (p.b.clamp(0.0, 1.0) * 255.0) as u32;
    let n = 480usize;
    let (wf, hf) = (w as f64, h as f64);
    let aspect = hf / wf.max(1.0);

    // Point positions per mode. Unported modes fall back per group: circular
    // for 0..=1, centred oscilloscope otherwise.
    let mut prev: Option<(i32, i32)> = None;
    for i in 0..n {
        let v = wave_sample(data, i, n) * p.scale;
        let t = i as f64 / (n - 1) as f64;
        let (fx, fy) = match p.mode {
            0 | 1 => {
                // Circle around (wave_x, 1-wave_y), radius breathing with the
                // signal; wave_mystery spins it.
                let ang = t * std::f64::consts::TAU + p.mystery * std::f64::consts::PI;
                let r = 0.24 + 0.10 * v;
                (p.x + ang.cos() * r * aspect, (1.0 - p.y) + ang.sin() * r)
            }
            5 => {
                // Derivative-ish X/Y plot: pair adjacent samples.
                let v2 = wave_sample(data, (i + 24) % n, n) * p.scale;
                (p.x + v * 0.35 * aspect, (1.0 - p.y) + v2 * 0.35)
            }
            _ => {
                // Horizontal oscilloscope through (x, 1-y); wave_mystery tilts.
                let tilt = (t - 0.5) * p.mystery * 0.5;
                (t, (1.0 - p.y) + v * 0.18 + tilt)
            }
        };
        let px = (fx * (wf - 1.0)) as i32;
        let py = (fy * (hf - 1.0)) as i32;
        if p.dots {
            plot(fb, w, h, px, py, color, p.a, p.additive);
            if p.thick {
                plot(fb, w, h, px + 1, py, color, p.a, p.additive);
                plot(fb, w, h, px, py + 1, color, p.a, p.additive);
            }
        } else if let Some((qx, qy)) = prev {
            line(fb, w, h, qx, qy, px, py, color, p.a, p.additive, p.thick);
        }
        prev = Some((px, py));
    }
}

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
