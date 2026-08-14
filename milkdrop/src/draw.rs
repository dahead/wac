//! The geometry draw list: wave/shape/border/motion drawing *emits*
//! primitives instead of writing pixels, and a backend rasterizes the list —
//! [`render_cpu`] here (the pixel-exact software path used by tests, the
//! `--shot` tools, and the fallback when GPU init fails), or the wgpu
//! renderer (which consumes the same list as vertex buffers).
//!
//! The primitive set mirrors what the original feeds D3D9: point lists,
//! line strips (flattened to independent segments), gouraud triangles with
//! optional texturing from a snapshot of the frame being drawn on, plus two
//! specials that keep the CPU path bit-identical to the pre-DrawList code
//! (axis-aligned border rects and the `darken_center` diamond).

/// Per-vertex data. `rgb` is `0x00RRGGBB`; `a` is 0..1. `u`/`v` are only
/// read by textured triangles.
#[derive(Debug, Clone, Copy)]
pub struct Vertex {
    pub x: f32,
    pub y: f32,
    pub u: f32,
    pub v: f32,
    pub rgb: u32,
    pub a: f32,
}

impl Vertex {
    pub fn flat(x: f32, y: f32, rgb: u32, a: f32) -> Self {
        Self {
            x,
            y,
            u: 0.0,
            v: 0.0,
            rgb,
            a,
        }
    }
}

/// Framebuffer blend mode (the two the original uses for geometry).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Blend {
    /// SRCALPHA / INVSRCALPHA over.
    Alpha,
    /// SRCALPHA / ONE saturating add.
    Additive,
}

/// One primitive batch. `start..start+count` indexes [`DrawList::verts`].
#[derive(Debug, Clone, Copy)]
pub enum Prim {
    /// `size`×`size` pixel squares anchored at each vertex (int-cast x/y).
    Points {
        blend: Blend,
        size: i32,
        start: usize,
        count: usize,
    },
    /// Independent line segments: consecutive vertex pairs. The CPU path
    /// draws each segment flat with the first vertex's color (matching the
    /// old code); a GPU backend may gouraud-interpolate, which is what the
    /// original's D3D line strips actually did.
    Segs {
        blend: Blend,
        start: usize,
        count: usize,
    },
    /// Gouraud triangles: consecutive vertex triples. `textured` samples the
    /// most recent [`Prim::Snapshot`] at the vertex UVs, D3D-modulated with
    /// the diffuse color.
    Tris {
        blend: Blend,
        textured: bool,
        start: usize,
        count: usize,
    },
    /// Axis-aligned filled rect `[x0,x1)×[y0,y1)`, flat color, alpha blend.
    Rect {
        x0: i32,
        y0: i32,
        x1: i32,
        y1: i32,
        rgb: u32,
        a: f64,
    },
    /// Snapshot the framebuffer as the sampling source for later textured
    /// triangles (the original samples the surface it is drawing onto; a
    /// snapshot pins down *when*).
    Snapshot,
    /// The `darken_center` diamond: a black 4-triangle fan at screen center,
    /// alpha 3/32 fading linearly (L1) to 0 over a 0.05 half-size.
    DarkenCenter,
}

/// An ordered list of primitives over a shared vertex pool.
#[derive(Debug, Default)]
pub struct DrawList {
    pub verts: Vec<Vertex>,
    pub prims: Vec<Prim>,
}

impl DrawList {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn clear(&mut self) {
        self.verts.clear();
        self.prims.clear();
    }

    pub fn is_empty(&self) -> bool {
        self.prims.is_empty()
    }

    /// Append one point (merges into the previous batch when compatible).
    pub fn point(&mut self, blend: Blend, size: i32, v: Vertex) {
        let idx = self.verts.len();
        self.verts.push(v);
        if let Some(Prim::Points {
            blend: b,
            size: s,
            start,
            count,
        }) = self.prims.last_mut()
            && *b == blend
            && *s == size
            && *start + *count == idx
        {
            *count += 1;
            return;
        }
        self.prims.push(Prim::Points {
            blend,
            size,
            start: idx,
            count: 1,
        });
    }

    /// Append one segment (merges into the previous batch when compatible).
    pub fn seg(&mut self, blend: Blend, v0: Vertex, v1: Vertex) {
        let idx = self.verts.len();
        self.verts.push(v0);
        self.verts.push(v1);
        if let Some(Prim::Segs {
            blend: b,
            start,
            count,
        }) = self.prims.last_mut()
            && *b == blend
            && *start + *count == idx
        {
            *count += 2;
            return;
        }
        self.prims.push(Prim::Segs {
            blend,
            start: idx,
            count: 2,
        });
    }

    /// Append one triangle (merges into the previous batch when compatible).
    pub fn tri(&mut self, blend: Blend, textured: bool, v0: Vertex, v1: Vertex, v2: Vertex) {
        let idx = self.verts.len();
        self.verts.extend([v0, v1, v2]);
        if let Some(Prim::Tris {
            blend: b,
            textured: t,
            start,
            count,
        }) = self.prims.last_mut()
            && *b == blend
            && *t == textured
            && *start + *count == idx
        {
            *count += 3;
            return;
        }
        self.prims.push(Prim::Tris {
            blend,
            textured,
            start: idx,
            count: 3,
        });
    }

    pub fn rect(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, rgb: u32, a: f64) {
        self.prims.push(Prim::Rect {
            x0,
            y0,
            x1,
            y1,
            rgb,
            a,
        });
    }

    pub fn snapshot(&mut self) {
        self.prims.push(Prim::Snapshot);
    }

    pub fn darken_center(&mut self) {
        self.prims.push(Prim::DarkenCenter);
    }
}

// ---------------------------------------------------------------------------
// CPU rasterizer.
// ---------------------------------------------------------------------------

/// Blend one pixel: additive saturating add, or alpha-over.
fn blend_px(dst: &mut u32, color: u32, alpha: f64, additive: bool) {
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
fn plot(fb: &mut [u32], w: usize, h: usize, x: i32, y: i32, color: u32, a: f64, add: bool) {
    if x >= 0 && y >= 0 && (x as usize) < w && (y as usize) < h {
        blend_px(&mut fb[y as usize * w + x as usize], color, a, add);
    }
}

/// Bresenham line.
#[allow(clippy::too_many_arguments)]
fn line(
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
) {
    let dx = (x1 - x0).abs();
    let dy = -(y1 - y0).abs();
    let sx = if x0 < x1 { 1 } else { -1 };
    let sy = if y0 < y1 { 1 } else { -1 };
    let mut err = dx + dy;
    let (mut x, mut y) = (x0, y0);
    loop {
        plot(fb, w, h, x, y, color, a, add);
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

/// Rasterize one gouraud triangle, optionally texture-modulated from `tex`.
#[allow(clippy::too_many_arguments)]
fn raster_tri(
    fb: &mut [u32],
    w: usize,
    h: usize,
    v0: &Vertex,
    v1: &Vertex,
    v2: &Vertex,
    additive: bool,
    tex: Option<&[u32]>,
) {
    let (x0, y0) = (v0.x, v0.y);
    let (x1, y1) = (v1.x, v1.y);
    let (x2, y2) = (v2.x, v2.y);
    let area = (x1 - x0) * (y2 - y0) - (x2 - x0) * (y1 - y0);
    if area.abs() < 1e-6 {
        return;
    }
    let inv_area = 1.0 / area;
    let min_x = x0.min(x1).min(x2).floor().max(0.0) as usize;
    let max_x = (x0.max(x1).max(x2).ceil() as usize).min(w.saturating_sub(1));
    let min_y = y0.min(y1).min(y2).floor().max(0.0) as usize;
    let max_y = (y0.max(y1).max(y2).ceil() as usize).min(h.saturating_sub(1));

    for py in min_y..=max_y {
        let fy = py as f32 + 0.5;
        for px in min_x..=max_x {
            let fx = px as f32 + 0.5;
            // Barycentric weights (sign-consistent with `area`).
            let w0 = ((x1 - fx) * (y2 - fy) - (x2 - fx) * (y1 - fy)) * inv_area;
            let w1 = ((x2 - fx) * (y0 - fy) - (x0 - fx) * (y2 - fy)) * inv_area;
            let w2 = 1.0 - w0 - w1;
            if w0 < 0.0 || w1 < 0.0 || w2 < 0.0 {
                continue;
            }
            let ch = |shift: u32| -> u32 {
                (((v0.rgb >> shift) & 0xff) as f32 * w0
                    + (((v1.rgb >> shift) & 0xff) as f32 * w1
                        + ((v2.rgb >> shift) & 0xff) as f32 * w2)) as u32
            };
            let mut rgb = ch(16) << 16 | ch(8) << 8 | ch(0);
            let alpha = v0.a * w0 + (v1.a * w1 + v2.a * w2);
            if let Some(t) = tex {
                let u = v0.u * w0 + v1.u * w1 + v2.u * w2;
                let v = v0.v * w0 + v1.v * w1 + v2.v * w2;
                let tc = crate::warp::sample_bilinear(t, w, h, u, v, false);
                // D3D modulate: texture × diffuse, per channel.
                let mul =
                    |shift: u32| (((tc >> shift) & 0xff) * ((rgb >> shift) & 0xff) / 255) << shift;
                rgb = mul(16) | mul(8) | mul(0);
            }
            blend_px(&mut fb[py * w + px], rgb, alpha as f64, additive);
        }
    }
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
            blend_px(&mut fb[y as usize * w + x as usize], c, a, false);
        }
    }
}

/// The `darken_center` diamond, analytically (linear fan == 1 − L1 fraction).
fn darken_center(fb: &mut [u32], w: usize, h: usize) {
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
            let t = 1.0 - ((px as f64 + 0.5 - cx).abs() / rx + (py as f64 + 0.5 - cy).abs() / ry);
            if t > 0.0 {
                blend_px(&mut fb[py * w + px], 0, t * 3.0 / 32.0, false);
            }
        }
    }
}

/// Rasterize `list` onto `fb` in order — the software backend.
pub fn render_cpu(fb: &mut [u32], w: usize, h: usize, list: &DrawList) {
    let mut snap: Option<Vec<u32>> = None;
    for prim in &list.prims {
        match *prim {
            Prim::Snapshot => snap = Some(fb.to_vec()),
            Prim::Points {
                blend,
                size,
                start,
                count,
            } => {
                let add = blend == Blend::Additive;
                for v in &list.verts[start..start + count] {
                    let (xi, yi) = (v.x as i32, v.y as i32);
                    for oy in 0..size {
                        for ox in 0..size {
                            plot(fb, w, h, xi + ox, yi + oy, v.rgb, v.a as f64, add);
                        }
                    }
                }
            }
            Prim::Segs {
                blend,
                start,
                count,
            } => {
                let add = blend == Blend::Additive;
                for pair in list.verts[start..start + count].chunks_exact(2) {
                    let (v0, v1) = (&pair[0], &pair[1]);
                    line(
                        fb,
                        w,
                        h,
                        v0.x as i32,
                        v0.y as i32,
                        v1.x as i32,
                        v1.y as i32,
                        v0.rgb,
                        v0.a as f64,
                        add,
                    );
                }
            }
            Prim::Tris {
                blend,
                textured,
                start,
                count,
            } => {
                let add = blend == Blend::Additive;
                let tex = if textured { snap.as_deref() } else { None };
                // A textured tri with no snapshot draws untextured (callers
                // always push Snapshot first; this is belt-and-braces).
                for t in list.verts[start..start + count].chunks_exact(3) {
                    raster_tri(fb, w, h, &t[0], &t[1], &t[2], add, tex);
                }
            }
            Prim::Rect {
                x0,
                y0,
                x1,
                y1,
                rgb,
                a,
            } => fill_rect(fb, w, h, x0, y0, x1, y1, rgb, a),
            Prim::DarkenCenter => darken_center(fb, w, h),
        }
    }
}
