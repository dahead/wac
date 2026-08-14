//! [`DrawList`] → GPU vertex conversion. Points and rects expand to quads,
//! the darken-center diamond to its 4-triangle fan; snapshot markers split
//! the stream into steps so the renderer can copy the target texture between
//! render passes (textured shapes sample the frame as of that point).

use crate::draw::{Blend, DrawList, Prim, Vertex};

/// One GPU vertex: NDC position, canvas UV, straight-alpha color.
#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub struct GVert {
    pub pos: [f32; 2],
    pub uv: [f32; 2],
    pub color: [f32; 4],
}

pub const GVERT_LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: std::mem::size_of::<GVert>() as wgpu::BufferAddress,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4],
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Topology {
    Tris,
    Lines,
}

/// One renderer step: a draw over a vertex range, or a snapshot copy.
#[derive(Debug, Clone, Copy)]
pub enum Step {
    Draw {
        topology: Topology,
        blend: Blend,
        textured: bool,
        start: u32,
        count: u32,
    },
    Snapshot,
}

/// The converted list: one vertex pool + the ordered steps over it.
#[derive(Debug, Default)]
pub struct Converted {
    pub verts: Vec<GVert>,
    pub steps: Vec<Step>,
}

struct Emitter<'a> {
    out: &'a mut Converted,
    w: f32,
    h: f32,
}

impl Emitter<'_> {
    fn ndc(&self, x: f32, y: f32) -> [f32; 2] {
        [(x / self.w) * 2.0 - 1.0, 1.0 - (y / self.h) * 2.0]
    }

    fn gv(&self, x: f32, y: f32, v: &Vertex) -> GVert {
        GVert {
            pos: self.ndc(x, y),
            uv: [v.u, v.v],
            color: [
                ((v.rgb >> 16) & 0xff) as f32 / 255.0,
                ((v.rgb >> 8) & 0xff) as f32 / 255.0,
                (v.rgb & 0xff) as f32 / 255.0,
                v.a,
            ],
        }
    }

    /// Append vertices as one draw step (merging with a compatible last step).
    fn push(&mut self, topology: Topology, blend: Blend, textured: bool, verts: &[GVert]) {
        let start = self.out.verts.len() as u32;
        self.out.verts.extend_from_slice(verts);
        if let Some(Step::Draw {
            topology: t,
            blend: b,
            textured: tx,
            start: s,
            count,
        }) = self.out.steps.last_mut()
            && *t == topology
            && *b == blend
            && *tx == textured
            && *s + *count == start
        {
            *count += verts.len() as u32;
            return;
        }
        self.out.steps.push(Step::Draw {
            topology,
            blend,
            textured,
            start,
            count: verts.len() as u32,
        });
    }

    /// An axis-aligned quad over pixel corners `[x0,x1)×[y0,y1)` as 2 tris.
    fn quad(&mut self, blend: Blend, x0: f32, y0: f32, x1: f32, y1: f32, color: [f32; 4]) {
        let v = |x: f32, y: f32| GVert {
            pos: self.ndc(x, y),
            uv: [0.0, 0.0],
            color,
        };
        let (a, b, c, d) = (v(x0, y0), v(x1, y0), v(x1, y1), v(x0, y1));
        self.push(Topology::Tris, blend, false, &[a, b, c, a, c, d]);
    }
}

/// Convert a [`DrawList`] for the GPU geometry pass.
pub fn convert(list: &DrawList, w: usize, h: usize) -> Converted {
    let mut out = Converted::default();
    let mut e = Emitter {
        out: &mut out,
        w: w as f32,
        h: h as f32,
    };
    for prim in &list.prims {
        match *prim {
            Prim::Snapshot => e.out.steps.push(Step::Snapshot),
            Prim::Points {
                blend,
                size,
                start,
                count,
            } => {
                for v in &list.verts[start..start + count] {
                    // Anchor like the CPU path: int-cast, then size×size pixels.
                    let (xi, yi) = (v.x as i32 as f32, v.y as i32 as f32);
                    let color = e.gv(0.0, 0.0, v).color;
                    e.quad(blend, xi, yi, xi + size as f32, yi + size as f32, color);
                }
            }
            Prim::Segs {
                blend,
                start,
                count,
            } => {
                let gv: Vec<GVert> = list.verts[start..start + count]
                    .iter()
                    // Pixel centers, matching the Bresenham endpoints.
                    .map(|v| e.gv(v.x as i32 as f32 + 0.5, v.y as i32 as f32 + 0.5, v))
                    .collect();
                e.push(Topology::Lines, blend, false, &gv);
            }
            Prim::Tris {
                blend,
                textured,
                start,
                count,
            } => {
                let gv: Vec<GVert> = list.verts[start..start + count]
                    .iter()
                    .map(|v| e.gv(v.x, v.y, v))
                    .collect();
                e.push(Topology::Tris, blend, textured, &gv);
            }
            Prim::Rect {
                x0,
                y0,
                x1,
                y1,
                rgb,
                a,
            } => {
                let color = [
                    ((rgb >> 16) & 0xff) as f32 / 255.0,
                    ((rgb >> 8) & 0xff) as f32 / 255.0,
                    (rgb & 0xff) as f32 / 255.0,
                    a as f32,
                ];
                e.quad(
                    Blend::Alpha,
                    x0 as f32,
                    y0 as f32,
                    x1 as f32,
                    y1 as f32,
                    color,
                );
            }
            Prim::DarkenCenter => {
                // 4 triangles: center at alpha 3/32, diamond points at 0 —
                // barycentric interpolation reproduces the L1 fan exactly.
                let (w, h) = (e.w, e.h);
                let aspy = if w >= h { h / w } else { 1.0 };
                let rx = 0.05 * aspy * w * 0.5;
                let ry = 0.05 * h * 0.5;
                let (cx, cy) = (w * 0.5, h * 0.5);
                let v = |x: f32, y: f32, a: f32| GVert {
                    pos: e.ndc(x, y),
                    uv: [0.0, 0.0],
                    color: [0.0, 0.0, 0.0, a],
                };
                let c = v(cx, cy, 3.0 / 32.0);
                let r = v(cx + rx, cy, 0.0);
                let t = v(cx, cy - ry, 0.0);
                let l = v(cx - rx, cy, 0.0);
                let b = v(cx, cy + ry, 0.0);
                e.push(
                    Topology::Tris,
                    Blend::Alpha,
                    false,
                    &[c, r, t, c, t, l, c, l, b, c, b, r],
                );
            }
        }
    }
    out
}
