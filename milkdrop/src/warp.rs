//! The MilkDrop warp step: run the `per_pixel` code on a coarse mesh, derive a
//! source UV per vertex (zoom/stretch/warp/rotate/translate — the MilkDrop 1
//! fixed-function transform), then bilinearly interpolate UVs across each mesh
//! cell and resample the previous frame into the next one, faded by `decay`.

use eel::Program;
use vis_api::VisData;

use crate::vars::Vars;

/// Mesh density (cells). MilkDrop's default grid is in this ballpark; the
/// per-vertex EEL cost scales with this, the per-pixel cost doesn't.
pub const MESH_X: usize = 32;
pub const MESH_Y: usize = 24;

/// Static per-frame inputs to the warp transform.
#[derive(Debug, Clone, Copy)]
pub struct WarpParams {
    /// `fWarpAnimSpeed` — scales the warp animation clock.
    pub anim_speed: f64,
    /// `fWarpScale` — spatial scale of the warp ripple.
    pub scale: f64,
    /// Seconds since the preset started (the warp clock).
    pub time: f64,
    /// Per-frame `decay` (applied to every resampled pixel).
    pub decay: f64,
    /// `wrap` — tile the source texture instead of clamping at the edges.
    pub wrap: bool,
}

/// Per-vertex geometry the way the original precomputes it (plugin.cpp mesh
/// init): `xn` in `-1..1` (+right), `yu` in `-1..1` **+up**, `rad` the
/// aspect-scaled distance from center (NOT normalized — it reaches
/// `sqrt(aspx²+aspy²)` ≈ 1.25 in a 4:3 corner), `ang` a plain
/// `atan2(y·aspy, x·aspx)` in `-π..π`.
pub(crate) fn vertex_geom(fx: f64, fy: f64, aspx: f64, aspy: f64) -> (f64, f64, f64, f64) {
    let xn = fx * 2.0 - 1.0;
    let yu = 1.0 - fy * 2.0;
    let rad = (xn * xn * aspx * aspx + yu * yu * aspy * aspy).sqrt();
    let ang = (yu * aspy).atan2(xn * aspx);
    (xn, yu, rad, ang)
}

/// Compute the source UV for one mesh vertex from the (post-`per_pixel`)
/// variable values — a straight port of ComputeGridAlphaValues in
/// milkdropfs.cpp. `xn`/`yu` are the vertex position in NDC (`-1..1`, y up,
/// matching the original's `m_verts[n]`); the returned UV has v=0 at the top.
#[allow(clippy::too_many_arguments)]
fn vertex_uv(
    v: &Vars,
    xn: f64,
    yu: f64,
    rad: f64,
    p: &WarpParams,
    aspx: f64,
    aspy: f64,
    texel_off: (f64, f64),
) -> (f32, f32) {
    let zoom = v.ctx.get(v.zoom);
    let zoomexp = v.ctx.get(v.zoomexp);
    let rot = v.ctx.get(v.rot);
    let warp = v.ctx.get(v.warp);
    let cx = v.ctx.get(v.cx);
    let cy = v.ctx.get(v.cy);
    let dx = v.ctx.get(v.dx);
    let dy = v.ctx.get(v.dy);
    let sx = v.ctx.get(v.sx).max(1e-6);
    let sy = v.ctx.get(v.sy).max(1e-6);

    // Zoom, weighted by zoomexp across the radius (MilkDrop's zoom2 curve).
    // The abs/min guards aren't in the original (it lets powf go NaN); they
    // only kick in on degenerate presets.
    let zoom2 = zoom.abs().max(1e-6).powf(zoomexp.powf(rad * 2.0 - 1.0));
    let inv = 1.0 / zoom2;

    // Initial texcoords with built-in zoom, in aspect-corrected UV space
    // (the aspect fix is undone again after rotation/translation, exactly
    // like the original).
    let mut u = xn * aspx * 0.5 * inv + 0.5;
    let mut vv = -yu * aspy * 0.5 * inv + 0.5;

    // Stretch about (cx, cy).
    u = (u - cx) / sx + cx;
    vv = (vv - cy) / sy + cy;

    // The classic four-phase warp ripple (constants from MilkDrop 1; the
    // spatial inputs are the raw NDC verts, not the aspect-corrected UVs).
    if warp != 0.0 {
        let wt = p.time * p.anim_speed;
        let wsi = 1.0 / p.scale.max(1e-3);
        let f0 = 11.68 + 4.0 * (wt * 1.413 + 10.0).cos();
        let f1 = 8.77 + 3.0 * (wt * 1.113 + 7.0).cos();
        let f2 = 10.54 + 3.0 * (wt * 1.233 + 3.0).cos();
        let f3 = 11.49 + 4.0 * (wt * 0.933 + 5.0).cos();
        let w = warp * 0.0035;
        u += w * (wt * 0.333 + wsi * (xn * f0 - yu * f3)).sin();
        vv += w * (wt * 0.375 - wsi * (xn * f2 + yu * f1)).cos();
        u += w * (wt * 0.753 - wsi * (xn * f1 - yu * f2)).cos();
        vv += w * (wt * 0.825 + wsi * (xn * f0 + yu * f3)).sin();
    }

    // Rotate about (cx, cy), then translate.
    let (s, c) = rot.sin_cos();
    let (ur, vr) = (u - cx, vv - cy);
    u = ur * c - vr * s + cx;
    vv = ur * s + vr * c + cy;
    u -= dx;
    vv -= dy;

    // Undo the aspect fix, then the final half-texel offset (keeps an
    // identity warp texel-exact instead of smearing half a pixel per frame).
    u = (u - 0.5) / aspx + 0.5 + texel_off.0;
    vv = (vv - 0.5) / aspy + 0.5 + texel_off.1;

    (u as f32, vv as f32)
}

/// Bilinearly sample `src` (w×h, `0x00RRGGBB`) at texel-space (`u*w`, `v*h`),
/// wrapping or clamping according to `wrap`.
pub(crate) fn sample_bilinear(src: &[u32], w: usize, h: usize, u: f32, v: f32, wrap: bool) -> u32 {
    let fx = u * w as f32 - 0.5;
    let fy = v * h as f32 - 0.5;
    let x0 = fx.floor();
    let y0 = fy.floor();
    let txq = ((fx - x0) * 256.0) as u32;
    let tyq = ((fy - y0) * 256.0) as u32;
    let idx = |mut x: i64, mut y: i64| -> usize {
        if wrap {
            x = x.rem_euclid(w as i64);
            y = y.rem_euclid(h as i64);
        } else {
            x = x.clamp(0, w as i64 - 1);
            y = y.clamp(0, h as i64 - 1);
        }
        y as usize * w + x as usize
    };
    let (x0, y0) = (x0 as i64, y0 as i64);
    let p00 = src[idx(x0, y0)];
    let p10 = src[idx(x0 + 1, y0)];
    let p01 = src[idx(x0, y0 + 1)];
    let p11 = src[idx(x0 + 1, y0 + 1)];
    // Per-channel bilinear in 8.8 fixed point (signed — b may be below a).
    let lerp =
        |a: u32, b: u32, t: u32| (a as i64 + (((b as i64 - a as i64) * t as i64) >> 8)) as u32;
    let mut out = 0u32;
    for shift in [16, 8, 0] {
        let c00 = (p00 >> shift) & 0xff;
        let c10 = (p10 >> shift) & 0xff;
        let c01 = (p01 >> shift) & 0xff;
        let c11 = (p11 >> shift) & 0xff;
        let top = lerp(c00, c10, txq);
        let bot = lerp(c01, c11, txq);
        out |= (lerp(top, bot, tyq) & 0xff) << shift;
    }
    out
}

/// The per-vertex source-UV grid, (MESH_X+1) × (MESH_Y+1), v=0 at the top.
pub type UvGrid = [[(f32, f32); MESH_X + 1]; MESH_Y + 1];

/// Run the warp: `per_pixel` over the mesh, then resample `src` into `dst`.
/// `vars` must hold the post-`per_frame` state; the 10 warp variables are
/// re-seeded from it for every vertex (per-pixel writes don't leak sideways).
#[allow(clippy::too_many_arguments)]
pub fn run(
    src: &[u32],
    dst: &mut [u32],
    w: usize,
    h: usize,
    vars: &mut Vars,
    per_pixel: &Program,
    data: &VisData,
    p: &WarpParams,
) {
    let uvs = compute_uvs(w, h, vars, per_pixel, data, p);
    rasterize(src, dst, w, h, &uvs, p);
}

/// Compute the warp mesh's source UVs (the original's ComputeGridAlphaValues
/// pass). Also consumed by the motion-vector reverse-propagation lookup.
pub fn compute_uvs(
    w: usize,
    h: usize,
    vars: &mut Vars,
    per_pixel: &Program,
    data: &VisData,
    p: &WarpParams,
) -> Box<UvGrid> {
    // Frame-level values of the per-pixel-writable warp vars, restored before
    // each vertex's exec.
    let base = [
        (vars.zoom, vars.ctx.get(vars.zoom)),
        (vars.zoomexp, vars.ctx.get(vars.zoomexp)),
        (vars.rot, vars.ctx.get(vars.rot)),
        (vars.warp, vars.ctx.get(vars.warp)),
        (vars.cx, vars.ctx.get(vars.cx)),
        (vars.cy, vars.ctx.get(vars.cy)),
        (vars.dx, vars.ctx.get(vars.dx)),
        (vars.dy, vars.ctx.get(vars.dy)),
        (vars.sx, vars.ctx.get(vars.sx)),
        (vars.sy, vars.ctx.get(vars.sy)),
    ];

    // Aspect factors, from the framebuffer size like the original derives
    // them from its texture size: the long axis gets 1.0.
    let (aspx, aspy) = if w >= h {
        (1.0, h as f64 / w as f64)
    } else {
        (w as f64 / h as f64, 1.0)
    };
    let texel_off = (0.5 / w as f64, 0.5 / h as f64);

    // Per-vertex UVs, (MESH_X+1) × (MESH_Y+1).
    let mut uvs: Box<UvGrid> = Box::new([[(0f32, 0f32); MESH_X + 1]; MESH_Y + 1]);
    for (gy, row) in uvs.iter_mut().enumerate() {
        let fy = gy as f64 / MESH_Y as f64;
        for (gx, cell) in row.iter_mut().enumerate() {
            let fx = gx as f64 / MESH_X as f64;
            let (xn, yu, rad, mut ang) = vertex_geom(fx, fy, aspx, aspy);
            // The original forces the exact-center vertex's ang to 0.
            if gx == MESH_X / 2 && gy == MESH_Y / 2 {
                ang = 0.0;
            }
            for (r, val) in base {
                vars.ctx.set(r, val);
            }
            // x/y are aspect-corrected screen fractions (y down), exactly
            // as the original seeds var_pv_x/var_pv_y.
            vars.ctx.set(vars.x, xn * 0.5 * aspx + 0.5);
            vars.ctx.set(vars.y, -yu * 0.5 * aspy + 0.5);
            vars.ctx.set(vars.rad, rad);
            vars.ctx.set(vars.ang, ang);
            vars.ctx.exec(per_pixel, data);
            *cell = vertex_uv(vars, xn, yu, rad, p, aspx, aspy, texel_off);
        }
    }
    uvs
}

/// Rasterize each mesh cell: bilinear UV interpolation, bilinear sampling.
pub fn rasterize(src: &[u32], dst: &mut [u32], w: usize, h: usize, uvs: &UvGrid, p: &WarpParams) {
    let decay = ((p.decay.clamp(0.0, 1.0)) * 256.0) as u32;
    for gy in 0..MESH_Y {
        let y0 = gy * h / MESH_Y;
        let y1 = (gy + 1) * h / MESH_Y;
        for gx in 0..MESH_X {
            let x0 = gx * w / MESH_X;
            let x1 = (gx + 1) * w / MESH_X;
            let (uv00, uv10) = (uvs[gy][gx], uvs[gy][gx + 1]);
            let (uv01, uv11) = (uvs[gy + 1][gx], uvs[gy + 1][gx + 1]);
            for py in y0..y1 {
                let ty = (py - y0) as f32 / (y1 - y0).max(1) as f32;
                let ul = uv00.0 + (uv01.0 - uv00.0) * ty;
                let vl = uv00.1 + (uv01.1 - uv00.1) * ty;
                let ur = uv10.0 + (uv11.0 - uv10.0) * ty;
                let vr = uv10.1 + (uv11.1 - uv10.1) * ty;
                let row = py * w;
                for px in x0..x1 {
                    let tx = (px - x0) as f32 / (x1 - x0).max(1) as f32;
                    let u = ul + (ur - ul) * tx;
                    let v = vl + (vr - vl) * tx;
                    let c = sample_bilinear(src, w, h, u, v, p.wrap);
                    // decay fade in 8.8 fixed point, per channel.
                    let r = (((c >> 16) & 0xff) * decay) >> 8;
                    let g = (((c >> 8) & 0xff) * decay) >> 8;
                    let b = ((c & 0xff) * decay) >> 8;
                    dst[row + px] = (r << 16) | (g << 8) | b;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vertex_geom_matches_original_conventions() {
        let (aspx, aspy) = (1.0, 0.75); // 4:3 landscape
        // Center: rad 0.
        let (_, _, rad, _) = vertex_geom(0.5, 0.5, aspx, aspy);
        assert!(rad.abs() < 1e-12);
        // Corner rad is NOT normalized: sqrt(aspx² + aspy²) = 1.25 at 4:3.
        let (_, _, rad, _) = vertex_geom(1.0, 0.0, aspx, aspy);
        assert!((rad - 1.25).abs() < 1e-12, "corner rad {rad}");
        // Right-edge middle: rad 1 (long axis), ang 0.
        let (_, _, rad, ang) = vertex_geom(1.0, 0.5, aspx, aspy);
        assert!((rad - 1.0).abs() < 1e-12);
        assert!(ang.abs() < 1e-12);
        // Top-center: y is up, so ang = +π/2 (atan2 range, not 0..2π).
        let (_, yu, _, ang) = vertex_geom(0.5, 0.0, aspx, aspy);
        assert!((yu - 1.0).abs() < 1e-12);
        assert!((ang - std::f64::consts::FRAC_PI_2).abs() < 1e-12);
    }

    #[test]
    fn identity_warp_is_texel_stable() {
        // zoom=1, rot=0, warp=0, decay=1 must reproduce the source (±1 per
        // channel for float rounding) — the half-texel offset at work.
        let preset = crate::preset::parse("warp=0\n");
        let mut vars = Vars::new(&preset);
        vars.reset_frame();
        let pp = vars.ctx.compile("").unwrap();
        let (w, h) = (64usize, 48usize);
        let src: Vec<u32> = (0..w * h)
            .map(|i| {
                let x = (i % w) as u32;
                let y = (i / w) as u32;
                ((x * 4) & 0xff) << 16 | ((y * 5) & 0xff) << 8 | ((x * y) & 0xff)
            })
            .collect();
        let mut dst = vec![0u32; w * h];
        let p = WarpParams {
            anim_speed: 1.0,
            scale: 1.0,
            time: 0.0,
            decay: 1.0,
            wrap: false,
        };
        run(
            &src,
            &mut dst,
            w,
            h,
            &mut vars,
            &pp,
            &VisData::default(),
            &p,
        );
        for (i, (&a, &b)) in src.iter().zip(dst.iter()).enumerate() {
            for shift in [16, 8, 0] {
                let ca = (a >> shift) & 0xff;
                let cb = (b >> shift) & 0xff;
                assert!(
                    ca.abs_diff(cb) <= 1,
                    "pixel {i} shift {shift}: {ca:#x} vs {cb:#x}"
                );
            }
        }
    }
}
