//! Motion vectors (`mv_*`) — a port of DrawMotionVectors (milkdropfs.cpp):
//! an nX×nY grid of short trails stamped onto the feedback frame *before*
//! the warp resamples it, each trail pointing from its grid point toward
//! where the warp will fetch that pixel from (the original calls this
//! reverse propagation, looking the point up in the warp mesh's UVs).

use crate::draw::{Blend, DrawList, Vertex};
use crate::warp::{MESH_X, MESH_Y, UvGrid};

/// Post-`per_frame` values of the nine `mv_*` variables.
#[derive(Debug, Clone, Copy)]
pub struct MvParams {
    pub x: f64,
    pub y: f64,
    pub dx: f64,
    pub dy: f64,
    pub l: f64,
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
}

/// Bilinear lookup of the warp-source position for screen fraction (fx, fy)
/// (both top-down, like the UV grid). The original's ReversePropagatePoint.
fn reverse_propagate(uvs: &UvGrid, fx: f64, fy: f64) -> Option<(f64, f64)> {
    let gx = fx * MESH_X as f64;
    let gy = fy * MESH_Y as f64;
    let (x0, y0) = (gx.floor() as isize, gy.floor() as isize);
    let (dx, dy) = (gx - x0 as f64, gy - y0 as f64);
    let (x1, y1) = (x0 + 1, y0 + 1);
    if x0 < 0 || y0 < 0 || x1 > MESH_X as isize || y1 > MESH_Y as isize {
        return None;
    }
    let (x0, y0, x1, y1) = (x0 as usize, y0 as usize, x1 as usize, y1 as usize);
    let mut u = uvs[y0][x0].0 as f64 * (1.0 - dx) * (1.0 - dy);
    let mut v = uvs[y0][x0].1 as f64 * (1.0 - dx) * (1.0 - dy);
    u += uvs[y0][x1].0 as f64 * dx * (1.0 - dy);
    v += uvs[y0][x1].1 as f64 * dx * (1.0 - dy);
    u += uvs[y1][x0].0 as f64 * (1.0 - dx) * dy;
    v += uvs[y1][x0].1 as f64 * (1.0 - dx) * dy;
    u += uvs[y1][x1].0 as f64 * dx * dy;
    v += uvs[y1][x1].1 as f64 * dx * dy;
    Some((u, v))
}

/// Emit the motion-vector grid into `list` (drawn onto the pre-warp
/// feedback frame).
pub fn draw(list: &mut DrawList, w: usize, h: usize, uvs: &UvGrid, p: &MvParams) {
    if p.a < 0.001 {
        return;
    }
    let mut nx = p.x as i32;
    let mut ny = p.y as i32;
    let mut fdx = p.x - nx as f64;
    let mut fdy = p.y - ny as f64;
    if nx > 64 {
        nx = 64;
        fdx = 0.0;
    }
    if ny > 48 {
        ny = 48;
        fdy = 0.0;
    }
    if nx <= 0 || ny <= 0 {
        return;
    }
    fdx = fdx.clamp(0.0, 1.0);
    fdy = fdy.clamp(0.0, 1.0);

    let len_mult = p.l;
    let min_len = 1.0 / w as f64;
    let color = (crate::custom_wave::byte(p.r) << 16)
        | (crate::custom_wave::byte(p.g) << 8)
        | crate::custom_wave::byte(p.b);
    let alpha = crate::custom_wave::byte(p.a) as f64 / 255.0;

    for y in 0..ny {
        let fy = (y as f64 + 0.25) / (ny as f64 + fdy + 0.25 - 1.0) - p.dy;
        if !(0.0001..=0.9999).contains(&fy) {
            continue;
        }
        for x in 0..nx {
            let fx = (x as f64 + 0.25) / (nx as f64 + fdx + 0.25 - 1.0) + p.dx;
            if !(0.0001..=0.9999).contains(&fx) {
                continue;
            }
            let Some((mut fx2, mut fy2)) = reverse_propagate(uvs, fx, fy) else {
                continue;
            };
            // Enforce a minimum trail length (scaled by mv_l).
            let mut dx = (fx2 - fx) * len_mult;
            let mut dy = (fy2 - fy) * len_mult;
            let len = (dx * dx + dy * dy).sqrt();
            if len <= min_len {
                if len > 1e-8 {
                    let s = min_len / len;
                    dx *= s;
                    dy *= s;
                } else {
                    dx = min_len;
                    dy = min_len;
                }
            }
            fx2 = fx + dx;
            fy2 = fy + dy;
            list.seg(
                Blend::Alpha,
                Vertex::flat(
                    (fx * w as f64) as f32,
                    (fy * h as f64) as f32,
                    color,
                    alpha as f32,
                ),
                Vertex::flat(
                    (fx2 * w as f64) as f32,
                    (fy2 * h as f64) as f32,
                    color,
                    alpha as f32,
                ),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// An identity UV grid (u=fx, v=fy) for testing.
    fn identity_uvs() -> Box<UvGrid> {
        let mut g = Box::new([[(0f32, 0f32); MESH_X + 1]; MESH_Y + 1]);
        for (gy, row) in g.iter_mut().enumerate() {
            for (gx, c) in row.iter_mut().enumerate() {
                *c = (gx as f32 / MESH_X as f32, gy as f32 / MESH_Y as f32);
            }
        }
        g
    }

    #[test]
    fn draws_grid_of_minimum_trails() {
        let (w, h) = (64usize, 48usize);
        let mut fb = vec![0u32; w * h];
        let uvs = identity_uvs();
        let p = MvParams {
            x: 12.0,
            y: 9.0,
            dx: 0.0,
            dy: 0.0,
            l: 0.9,
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 1.0,
        };
        let mut list = DrawList::new();
        draw(&mut list, w, h, &uvs, &p);
        crate::draw::render_cpu(&mut fb, w, h, &list);
        let lit = fb.iter().filter(|&&px| px != 0).count();
        // 12×9 grid, identity warp → every trail collapses to min length
        // (1-2 pixels each).
        assert!(lit >= 12 * 9, "expected ~108 dots, lit={lit}");
    }

    #[test]
    fn zero_alpha_draws_nothing() {
        let (w, h) = (32usize, 24usize);
        let mut fb = vec![0u32; w * h];
        let uvs = identity_uvs();
        let p = MvParams {
            x: 12.0,
            y: 9.0,
            dx: 0.0,
            dy: 0.0,
            l: 0.9,
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 0.0,
        };
        let mut list = DrawList::new();
        draw(&mut list, w, h, &uvs, &p);
        crate::draw::render_cpu(&mut fb, w, h, &list);
        assert!(fb.iter().all(|&px| px == 0));
    }
}
