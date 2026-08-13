//! Waveform and border drawing on top of the warped frame — a port of the
//! original DrawWave (milkdropfs.cpp): all 8 wave modes (`wave_mode` is taken
//! `% 8`, so the unfinished spectrum mode 8 is unreachable in the original
//! too), the `fWaveScale/128` + `fWaveSmoothing` waveform preprocessing that
//! DrawWave's constants assume, volume-modulated alpha, color maximization,
//! the SmoothWave tessellation pass, and the thick/dots 4-pass draw.

use vis_api::{VIS_POINTS, VisData};

/// `NUM_WAVEFORM_SAMPLES` in the original.
const NUM_SAMPLES: usize = 480;

/// Everything the wave renderer needs, read out of the per-frame variables.
#[derive(Debug, Clone, Copy)]
pub struct WaveParams {
    pub mode: i32,
    /// `wave_x` (0..1). `wave_y` is top==1 ("backwards", kept that way in
    /// the original) — the final y-flip in the vertex pass undoes it.
    pub x: f64,
    pub y: f64,
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
    pub mystery: f64,
    pub dots: bool,
    pub thick: bool,
    pub additive: bool,
    /// `wave_brighten` (maximize color so the brightest channel hits 1).
    pub brighten: bool,
    /// `fWaveScale` (config scalar, not script-writable).
    pub scale: f64,
    /// `fWaveSmoothing` (0 = none, 0.9 = heavy).
    pub smoothing: f64,
    /// `bModWaveAlphaByVolume` + its start/end thresholds.
    pub mod_alpha: bool,
    pub mod_start: f64,
    pub mod_end: f64,
    /// Preset clock (drives the mode-0/1/5 spin).
    pub time: f64,
    /// Immediate relative bass/mid/treb (each ~1.0), for mod-alpha + mode 3.
    pub imm_rel: [f64; 3],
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

/// Better-than-linear wave smoothing (SmoothWave): roughly doubles the
/// point count with a -0.15/1.15/1.15/-0.15 4-tap.
pub(crate) fn smooth_wave(vi: &[(f32, f32, u32, u32)]) -> Vec<(f32, f32, u32, u32)> {
    const C1: f32 = -0.15;
    const C2: f32 = 1.15;
    const C3: f32 = 1.15;
    const C4: f32 = -0.15;
    const INV_SUM: f32 = 1.0 / (C1 + C2 + C3 + C4);
    let n = vi.len();
    if n < 2 {
        return vi.to_vec();
    }
    let mut vo = Vec::with_capacity(n * 2);
    let mut i_below = 0usize;
    for i in 0..n - 1 {
        let i_above = (i + 1).min(n - 1);
        let i_above2 = (i + 2).min(n - 1);
        vo.push(vi[i]);
        vo.push((
            (C1 * vi[i_below].0 + C2 * vi[i].0 + C3 * vi[i_above].0 + C4 * vi[i_above2].0)
                * INV_SUM,
            (C1 * vi[i_below].1 + C2 * vi[i].1 + C3 * vi[i_above].1 + C4 * vi[i_above2].1)
                * INV_SUM,
            vi[i].2,
            vi[i].3,
        ));
        i_below = i;
    }
    vo.push(vi[n - 1]);
    vo
}

/// The per-texture-size alpha multiplier tables the original switches on
/// `m_nTexSizeX` (256/512/1024/2048).
fn size_bucket(w: usize) -> usize {
    match w {
        0..=384 => 0,
        385..=768 => 1,
        769..=1536 => 2,
        _ => 3,
    }
}

/// Build the display waveform the way RenderFrame preprocesses `mysound`:
/// scale the ±128 samples by `fWaveScale/128`, then one-pole smooth.
fn display_waveform(data: &VisData, ch: usize, scale: f64, smoothing: f64) -> [f64; VIS_POINTS] {
    let mut out = [0f64; VIS_POINTS];
    let scale = scale / 128.0;
    let mix2 = smoothing;
    let mix1 = scale * (1.0 - mix2);
    out[0] = (data.waveform[ch][0] as f64 - 128.0) * scale;
    for i in 1..VIS_POINTS {
        out[i] = (data.waveform[ch][i] as f64 - 128.0) * mix1 + out[i - 1] * mix2;
    }
    out
}

/// Draw the basic waveform into `fb` — the DrawWave port. Vertices are built
/// in NDC exactly like the original, then y-flipped ("to stay consistent
/// with the pre-VMS milkdrop") and mapped to pixels.
// The original uses sloppy literals (6.28, 1.57) rather than 2π/π/2 — keep
// them for bit-fidelity.
#[allow(clippy::approx_constant)]
pub fn draw(fb: &mut [u32], w: usize, h: usize, data: &VisData, p: &WaveParams) {
    let f_l = display_waveform(data, 0, p.scale, p.smoothing);
    let f_r = display_waveform(data, 1, p.scale, p.smoothing);
    let (aspx, aspy) = if w >= h {
        (1.0, h as f64 / w as f64)
    } else {
        (w as f64 / h as f64, 1.0)
    };

    // Clamp + maximize color (DrawWave clamps, unlike the custom waves).
    let mut cr = p.r.clamp(0.0, 1.0);
    let mut cg = p.g.clamp(0.0, 1.0);
    let mut cb = p.b.clamp(0.0, 1.0);
    if p.brighten {
        let max = cr.max(cg).max(cb);
        if max > 0.01 {
            cr /= max;
            cg /= max;
            cb /= max;
        }
    }
    let color = ((cr * 255.0) as u32) << 16 | ((cg * 255.0) as u32) << 8 | (cb * 255.0) as u32;

    let pos_x = p.x * 2.0 - 1.0;
    let pos_y = p.y * 2.0 - 1.0;
    let wave = (p.mode.rem_euclid(8)) as usize;

    // Fold wave_mystery into -1..1 for the modes that need it bounded.
    let mut mystery = p.mystery;
    if matches!(wave, 0 | 1 | 4) && !(-1.0..=1.0).contains(&mystery) {
        mystery = mystery * 0.5 + 0.5;
        mystery -= mystery.floor();
        mystery = mystery.abs() * 2.0 - 1.0;
    }

    let mut alpha = p.a;
    let mod_alpha = |alpha: &mut f64, p: &WaveParams| {
        if p.mod_alpha {
            let vol = (p.imm_rel[0] + p.imm_rel[1] + p.imm_rel[2]) * 0.333;
            *alpha *= (vol - p.mod_start) / (p.mod_end - p.mod_start);
        }
        *alpha = alpha.clamp(0.0, 1.0);
    };

    let mut verts: Vec<(f64, f64)> = Vec::with_capacity(NUM_SAMPLES + 1);
    // Index where the strip breaks in two (mode 7's channel pair), or None.
    let mut brk: Option<usize> = None;

    match wave {
        0 => {
            // Circular wave.
            let n = NUM_SAMPLES / 2;
            let off = (NUM_SAMPLES - n) / 2;
            mod_alpha(&mut alpha, p);
            let inv = 1.0 / (n as f64 - 1.0);
            for i in 0..n {
                let mut rad = 0.5 + 0.4 * f_r[i + off] + mystery;
                let ang = i as f64 * inv * 6.28 + p.time * 0.2;
                if i < n / 10 {
                    let mut mix = i as f64 / (n as f64 * 0.1);
                    mix = 0.5 - 0.5 * (mix * std::f64::consts::PI).cos();
                    let rad2 = 0.5 + 0.4 * f_r[i + n + off] + mystery;
                    rad = rad2 * (1.0 - mix) + rad * mix;
                }
                verts.push((
                    rad * ang.cos() * aspy + pos_x,
                    rad * ang.sin() * aspx + pos_y,
                ));
            }
            // Duplicate the first vertex to close the loop.
            verts.push(verts[0]);
        }
        1 => {
            // X-Y osc. that goes around in a spiral, in time.
            alpha *= 1.25;
            mod_alpha(&mut alpha, p);
            let n = NUM_SAMPLES / 2;
            for i in 0..n {
                let rad = 0.53 + 0.43 * f_r[i] + mystery;
                let ang = f_l[i + 32] * 1.57 + p.time * 2.3;
                verts.push((
                    rad * ang.cos() * aspy + pos_x,
                    rad * ang.sin() * aspx + pos_y,
                ));
            }
        }
        2 | 3 => {
            // Centered spiro; 2 = faint constant alpha, 3 = alpha tied to
            // treble volume.
            if wave == 2 {
                alpha *= [0.07, 0.09, 0.11, 0.13][size_bucket(w)];
            } else {
                alpha = [0.075, 0.15, 0.22, 0.33][size_bucket(w)];
                alpha *= 1.3;
                alpha *= p.imm_rel[2] * p.imm_rel[2];
            }
            mod_alpha(&mut alpha, p);
            for i in 0..NUM_SAMPLES {
                verts.push((f_r[i] * aspy + pos_x, f_l[i + 32] * aspx + pos_y));
            }
        }
        4 => {
            // Horizontal "script", left channel, with momentum.
            let n = NUM_SAMPLES.min(w / 3).max(2);
            let off = (NUM_SAMPLES - n) / 2;
            mod_alpha(&mut alpha, p);
            let w1 = 0.45 + 0.5 * (mystery * 0.5 + 0.5);
            let w2 = 1.0 - w1;
            let inv = 1.0 / n as f64;
            for i in 0..n {
                let mut x = -1.0 + 2.0 * (i as f64 * inv) + pos_x + f_r[i + 25 + off] * 0.44;
                let mut y = f_l[i + off] * 0.47 + pos_y;
                if i > 1 {
                    let (px1, py1) = verts[i - 1];
                    let (px2, py2) = verts[i - 2];
                    x = x * w2 + w1 * (px1 * 2.0 - px2);
                    y = y * w2 + w1 * (py1 * 2.0 - py2);
                }
                verts.push((x, y));
            }
        }
        5 => {
            // Weird explosive complex-number thingy.
            alpha *= [0.07, 0.09, 0.11, 0.13][size_bucket(w)];
            mod_alpha(&mut alpha, p);
            let (s, c) = (p.time * 0.3).sin_cos();
            for i in 0..NUM_SAMPLES {
                let x0 = f_r[i] * f_l[i + 32] + f_l[i] * f_r[i + 32];
                let y0 = f_r[i] * f_r[i] - f_l[i + 32] * f_l[i + 32];
                verts.push((
                    (x0 * c - y0 * s) * aspy + pos_x,
                    (x0 * s + y0 * c) * aspx + pos_y,
                ));
            }
        }
        _ => {
            // 6: angle-adjustable left channel (wave_mystery = angle,
            //    wave_x slides transversely, wave_y unused);
            // 7: same with both channels, wave_y sets the separation.
            let n = (NUM_SAMPLES / 2).min(w / 3).max(2);
            let off = (NUM_SAMPLES - n) / 2;
            mod_alpha(&mut alpha, p);
            let ang = 1.57 * mystery;
            let (dy0, dx0) = ang.sin_cos();
            let (perp_s, perp_c) = (ang + 1.57).sin_cos();
            let mut edge = [
                (pos_x * perp_c - dx0 * 3.0, pos_x * perp_s - dy0 * 3.0),
                (pos_x * perp_c + dx0 * 3.0, pos_x * perp_s + dy0 * 3.0),
            ];
            // Clip both endpoints against the (slightly lenient) screen box.
            for i in 0..2 {
                let o = 1 - i;
                for j in 0..4 {
                    let (t, clip) = match j {
                        0 if edge[i].0 > 1.1 => ((1.1 - edge[o].0) / (edge[i].0 - edge[o].0), true),
                        1 if edge[i].0 < -1.1 => {
                            ((-1.1 - edge[o].0) / (edge[i].0 - edge[o].0), true)
                        }
                        2 if edge[i].1 > 1.1 => ((1.1 - edge[o].1) / (edge[i].1 - edge[o].1), true),
                        3 if edge[i].1 < -1.1 => {
                            ((-1.1 - edge[o].1) / (edge[i].1 - edge[o].1), true)
                        }
                        _ => (0.0, false),
                    };
                    if clip {
                        let dx = edge[i].0 - edge[o].0;
                        let dy = edge[i].1 - edge[o].1;
                        edge[i] = (edge[o].0 + dx * t, edge[o].1 + dy * t);
                    }
                }
            }
            let dx = (edge[1].0 - edge[0].0) / n as f64;
            let dy = (edge[1].1 - edge[0].1) / n as f64;
            let ang2 = dy.atan2(dx);
            let (perp_dy, perp_dx) = (ang2 + 1.57).sin_cos();
            if wave == 6 {
                for i in 0..n {
                    let f = 0.25 * f_l[i + off];
                    verts.push((
                        edge[0].0 + dx * i as f64 + perp_dx * f,
                        edge[0].1 + dy * i as f64 + perp_dy * f,
                    ));
                }
            } else {
                let sep = (pos_y * 0.5 + 0.5).powi(2);
                for i in 0..n {
                    let f = 0.25 * f_l[i + off] + sep;
                    verts.push((
                        edge[0].0 + dx * i as f64 + perp_dx * f,
                        edge[0].1 + dy * i as f64 + perp_dy * f,
                    ));
                }
                for i in 0..n {
                    let f = 0.25 * f_r[i + off] - sep;
                    verts.push((
                        edge[0].0 + dx * i as f64 + perp_dx * f,
                        edge[0].1 + dy * i as f64 + perp_dy * f,
                    ));
                }
                brk = Some(n);
            }
        }
    }

    // Reverse all y values (the VMS-era flip), then map to pixels. MilkDrop's
    // 2D projection is ortho with negative height: NDC y=-1 is the TOP of
    // the screen — so py = (1 + y_flipped)/2 = (1 - y_built)/2.
    if alpha < 0.004 {
        return;
    }
    let to_px = |(x, y): (f64, f64)| -> (f32, f32, u32, u32) {
        (
            ((x + 1.0) * 0.5 * w as f64) as f32,
            ((1.0 - y) * 0.5 * h as f64) as f32,
            color,
            255,
        )
    };
    let pv: Vec<_> = verts.into_iter().map(to_px).collect();

    // Tessellate (SmoothWave), respecting the mode-7 strip break.
    let (seg1, seg2): (Vec<_>, Option<Vec<_>>) = match brk {
        None => (smooth_wave(&pv), None),
        Some(b) => (smooth_wave(&pv[..b]), Some(smooth_wave(&pv[b..]))),
    };

    // Draw: thick or dots get 4 cumulative-offset passes (only at >=512px).
    let passes: &[(f32, f32)] = if (p.thick || p.dots) && w >= 512 {
        &[(0.0, 0.0), (1.0, 0.0), (1.0, 1.0), (0.0, 1.0)]
    } else {
        &[(0.0, 0.0)]
    };
    for &(ox, oy) in passes {
        for seg in std::iter::once(&seg1).chain(seg2.as_ref()) {
            if p.dots {
                for &(x, y, c, _) in seg {
                    plot(
                        fb,
                        w,
                        h,
                        (x + ox) as i32,
                        (y + oy) as i32,
                        c,
                        alpha,
                        p.additive,
                    );
                }
            } else {
                for pair in seg.windows(2) {
                    let (x0, y0, c, _) = pair[0];
                    let (x1, y1, ..) = pair[1];
                    line(
                        fb,
                        w,
                        h,
                        (x0 + ox) as i32,
                        (y0 + oy) as i32,
                        (x1 + ox) as i32,
                        (y1 + oy) as i32,
                        c,
                        alpha,
                        p.additive,
                        false,
                    );
                }
            }
        }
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
