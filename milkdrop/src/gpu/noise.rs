//! MilkDrop 2's synthesized noise textures — a port of AddNoiseTex /
//! AddNoiseVol (plugin.cpp): per-channel uniform noise (range 216 centered
//! at 128 for the smoothed variants), random in-row pixel swaps, then cubic
//! interpolation from the `zoom_factor`-spaced lattice across x, then y
//! (then z for the volumes).

use crate::blend::Rng;

/// `fCubicInterpolate`.
fn cubic(y0: f32, y1: f32, y2: f32, y3: f32, t: f32) -> f32 {
    let t2 = t * t;
    let a0 = y3 - y2 - y0 + y1;
    let a1 = y0 - y1 - a0;
    let a2 = y2 - y0;
    let a3 = y1;
    a0 * t * t2 + a1 * t2 + a2 * t + a3
}

/// `dwCubicInterpolate`: per-channel cubic on a packed RGBA dword, clamped.
fn dw_cubic(y0: u32, y1: u32, y2: u32, y3: u32, t: f32) -> u32 {
    let mut ret = 0u32;
    for shift in [0u32, 8, 16, 24] {
        let f = cubic(
            ((y0 >> shift) & 0xff) as f32 / 255.0,
            ((y1 >> shift) & 0xff) as f32 / 255.0,
            ((y2 >> shift) & 0xff) as f32 / 255.0,
            ((y3 >> shift) & 0xff) as f32 / 255.0,
            t,
        )
        .clamp(0.0, 1.0);
        ret |= ((f * 255.0) as u32) << shift;
    }
    ret
}

fn rand_texel(rng: &mut Rng, range: u32) -> u32 {
    let mut c = |sh: u32| ((rng.next_u64() as u32 % range) + range / 2) << sh;
    c(24) | c(16) | c(8) | c(0)
}

/// One 2D noise texture as RGBA bytes (`size`×`size`).
pub fn noise_2d(rng: &mut Rng, size: usize, zoom: usize) -> Vec<u8> {
    let range = if zoom > 1 { 216 } else { 256 };
    let mut px = vec![0u32; size * size];
    for y in 0..size {
        let row = &mut px[y * size..(y + 1) * size];
        for p in row.iter_mut() {
            *p = rand_texel(rng, range);
        }
        for _ in 0..size {
            let x1 = rng.next_u64() as usize % size;
            let x2 = rng.next_u64() as usize % size;
            row.swap(x1, x2);
        }
    }
    if zoom > 1 {
        // Across (x), on the lattice rows only.
        for y in (0..size).step_by(zoom) {
            for x in 0..size {
                if x % zoom != 0 {
                    let bx = (x / zoom) * zoom + size;
                    let g = |off: i64| px[y * size + ((bx as i64 + off) as usize % size)];
                    let z = zoom as i64;
                    let t = (x % zoom) as f32 / zoom as f32;
                    px[y * size + x] = dw_cubic(g(-z), g(0), g(z), g(2 * z), t);
                }
            }
        }
        // Down (y), every column.
        for x in 0..size {
            for y in 0..size {
                if y % zoom != 0 {
                    let by = (y / zoom) * zoom + size;
                    let g = |off: i64| px[((by as i64 + off) as usize % size) * size + x];
                    let z = zoom as i64;
                    let t = (y % zoom) as f32 / zoom as f32;
                    px[y * size + x] = dw_cubic(g(-z), g(0), g(z), g(2 * z), t);
                }
            }
        }
    }
    pack_rgba(&px)
}

/// One 3D noise volume as RGBA bytes (`size`³, slice-major).
pub fn noise_3d(rng: &mut Rng, size: usize, zoom: usize) -> Vec<u8> {
    let range = if zoom > 1 { 216 } else { 256 };
    let slice = size * size;
    let mut px = vec![0u32; slice * size];
    for z in 0..size {
        for y in 0..size {
            let row = &mut px[z * slice + y * size..z * slice + (y + 1) * size];
            for p in row.iter_mut() {
                *p = rand_texel(rng, range);
            }
            for _ in 0..size {
                let x1 = rng.next_u64() as usize % size;
                let x2 = rng.next_u64() as usize % size;
                row.swap(x1, x2);
            }
        }
    }
    if zoom > 1 {
        let zf = zoom as i64;
        // Across (x): lattice rows of lattice slices.
        for z in (0..size).step_by(zoom) {
            for y in (0..size).step_by(zoom) {
                for x in 0..size {
                    if x % zoom != 0 {
                        let bx = (x / zoom) * zoom + size;
                        let base = z * slice + y * size;
                        let g = |off: i64| px[base + ((bx as i64 + off) as usize % size)];
                        let t = (x % zoom) as f32 / zoom as f32;
                        px[base + x] = dw_cubic(g(-zf), g(0), g(zf), g(2 * zf), t);
                    }
                }
            }
        }
        // Down (y): all columns of lattice slices.
        for z in (0..size).step_by(zoom) {
            for x in 0..size {
                for y in 0..size {
                    if y % zoom != 0 {
                        let by = (y / zoom) * zoom + size;
                        let g = |off: i64| {
                            px[z * slice + ((by as i64 + off) as usize % size) * size + x]
                        };
                        let t = (y % zoom) as f32 / zoom as f32;
                        px[z * slice + y * size + x] = dw_cubic(g(-zf), g(0), g(zf), g(2 * zf), t);
                    }
                }
            }
        }
        // Through (z): everywhere.
        for x in 0..size {
            for y in 0..size {
                for z in 0..size {
                    if z % zoom != 0 {
                        let bz = (z / zoom) * zoom + size;
                        let g = |off: i64| {
                            px[((bz as i64 + off) as usize % size) * slice + y * size + x]
                        };
                        let t = (z % zoom) as f32 / zoom as f32;
                        px[z * slice + y * size + x] = dw_cubic(g(-zf), g(0), g(zf), g(2 * zf), t);
                    }
                }
            }
        }
    }
    pack_rgba(&px)
}

/// D3D ARGB dwords → RGBA bytes.
fn pack_rgba(px: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(px.len() * 4);
    for &p in px {
        out.extend([
            (p >> 16) as u8, // r
            (p >> 8) as u8,  // g
            p as u8,         // b
            (p >> 24) as u8, // a
        ]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn noise_is_nonconstant_and_sized() {
        // note: like the original, channel values (range/2 + rand%range) can
        // exceed 255 and bleed into the neighboring byte — so individual
        // byte ranges carry no invariant worth asserting.
        let mut rng = Rng(0x1234_5678_9abc_def1);
        let raw = noise_2d(&mut rng, 64, 1);
        assert_eq!(raw.len(), 64 * 64 * 4);
        let smooth = noise_2d(&mut rng, 64, 4);
        assert_eq!(smooth.len(), 64 * 64 * 4);
        let first = smooth[0];
        assert!(smooth.iter().step_by(4).any(|&v| v != first));
        // Smoothing interpolates: an off-lattice texel differs from flat
        // noise statistics — just check the two variants differ.
        assert_ne!(raw, smooth);
    }

    #[test]
    fn volume_has_expected_size() {
        let mut rng = Rng(42);
        let v = noise_3d(&mut rng, 8, 2);
        assert_eq!(v.len(), 8 * 8 * 8 * 4);
    }
}
