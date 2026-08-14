//! Preset-blend machinery — ports of RandomizeBlendPattern / GenPlasma
//! (plugin.cpp) and the per-frame variable mixing from RunPerFrameEquations
//! (milkdropfs.cpp).
//!
//! A soft cut runs both presets for `duration` seconds. Variables that don't
//! affect pixel motion are mixed with a cosine ramp (booleans snap at 0.5);
//! the pixel-motion vars blend through two UV meshes mixed per-vertex by a
//! random *pattern* — a directional wipe, plasma fractal, or radial sweep —
//! where each vertex's mix is `clamp(a·progress + c)` with per-vertex (a, c).

use crate::vars::Vars;
use crate::warp::{MESH_X, MESH_Y};

/// `CosineInterp` from utility.h.
pub fn cosine_interp(x: f64) -> f64 {
    0.5 - 0.5 * (x * std::f64::consts::PI).cos()
}

/// xorshift64 (the engine's stand-in for the original's `warand`).
#[derive(Debug, Clone)]
pub struct Rng(pub u64);

impl Rng {
    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    /// `FRAND` — uniform in `0..1`.
    pub fn frand(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Ongoing soft cut: the old preset's runtime plus timing + mesh pattern.
#[derive(Debug, Clone)]
pub struct BlendState {
    pub start_time: f64,
    pub duration: f64,
    /// 0..1, updated at the top of each frame.
    pub progress: f64,
    pub pattern: BlendPattern,
}

/// Per-mesh-vertex `(a, c)` so that `mix = clamp(a·t + c)` sweeps 0→1 over
/// the blend in the pattern's shape (`td_vertinfo` in plugin.h).
#[derive(Debug, Clone)]
pub struct BlendPattern {
    a: Vec<f64>,
    c: Vec<f64>,
}

const GRID_W: usize = MESH_X + 1;
const GRID_H: usize = MESH_Y + 1;

impl BlendPattern {
    /// Per-vertex UV mix for the current raw (un-cosined) blend progress:
    /// 0 = old preset's UV, 1 = new preset's.
    pub fn mix_at(&self, gx: usize, gy: usize, progress: f64) -> f64 {
        let n = gy * GRID_W + gx;
        (self.a[n] * progress + self.c[n]).clamp(0.0, 1.0)
    }

    /// RandomizeBlendPattern: mixtype `1 + rand%3` (the uniform type 0 is
    /// skipped in the original too).
    // The original uses sloppy literals (6.28, 1.41421) rather than
    // 2π/√2 — keep them for bit-fidelity.
    #[allow(clippy::approx_constant)]
    pub fn randomize(rng: &mut Rng, aspx: f64, aspy: f64) -> Self {
        let mut p = Self {
            a: vec![0.0; GRID_W * GRID_H],
            c: vec![0.0; GRID_W * GRID_H],
        };
        match 1 + rng.next_u64() % 3 {
            1 => {
                // Directional wipe.
                let ang = rng.frand() * 6.28;
                let (vy, vx) = ang.sin_cos();
                let band = 0.1 + 0.2 * rng.frand();
                let inv_band = 1.0 / band;
                let mut n = 0;
                for y in 0..GRID_H {
                    let fy = y as f64 / MESH_Y as f64 * aspy;
                    for x in 0..GRID_W {
                        let fx = x as f64 / MESH_X as f64 * aspx;
                        let mut t = (fx - 0.5) * vx + (fy - 0.5) * vy + 0.5;
                        t = (t - 0.5) / 2f64.sqrt() + 0.5;
                        p.a[n] = inv_band * (1.0 + band);
                        p.c[n] = -inv_band + inv_band * t;
                        n += 1;
                    }
                }
            }
            2 => {
                // Plasma transition.
                let band = 0.12 + 0.13 * rng.frand();
                let inv_band = 1.0 / band;
                p.c[0] = rng.frand();
                p.c[MESH_X] = rng.frand();
                p.c[MESH_Y * GRID_W] = rng.frand();
                p.c[MESH_Y * GRID_W + MESH_X] = rng.frand();
                p.gen_plasma(0, MESH_X, 0, MESH_Y, 0.25, rng, aspx, aspy);
                let (mut minc, mut maxc) = (p.c[0], p.c[0]);
                for &c in &p.c {
                    minc = minc.min(c);
                    maxc = maxc.max(c);
                }
                let mult = 1.0 / (maxc - minc);
                for n in 0..GRID_W * GRID_H {
                    let t = (p.c[n] - minc) * mult;
                    p.a[n] = inv_band * (1.0 + band);
                    p.c[n] = -inv_band + inv_band * t;
                }
            }
            _ => {
                // Radial blend.
                let band = 0.02 + 0.14 * rng.frand() + 0.34 * rng.frand();
                let inv_band = 1.0 / band;
                let dir = (rng.next_u64() % 2) as f64 * 2.0 - 1.0; // 1=outside-in
                let mut n = 0;
                for y in 0..GRID_H {
                    let dy = (y as f64 / MESH_Y as f64 - 0.5) * aspy;
                    for x in 0..GRID_W {
                        let dx = (x as f64 / MESH_X as f64 - 0.5) * aspx;
                        let mut t = (dx * dx + dy * dy).sqrt() * 1.41421;
                        if dir == -1.0 {
                            t = 1.0 - t;
                        }
                        p.a[n] = inv_band * (1.0 + band);
                        p.c[n] = -inv_band + inv_band * t;
                        n += 1;
                    }
                }
            }
        }
        p
    }

    /// GenPlasma: midpoint-displacement over `c` (recursion mirrors the
    /// original exactly, including the edge-only seeding conditions).
    #[allow(clippy::too_many_arguments)]
    fn gen_plasma(
        &mut self,
        x0: usize,
        x1: usize,
        y0: usize,
        y1: usize,
        dt: f64,
        rng: &mut Rng,
        aspx: f64,
        aspy: f64,
    ) {
        let midx = (x0 + x1) / 2;
        let midy = (y0 + y1) / 2;
        let t00 = self.c[y0 * GRID_W + x0];
        let t01 = self.c[y0 * GRID_W + x1];
        let t10 = self.c[y1 * GRID_W + x0];
        let t11 = self.c[y1 * GRID_W + x1];

        if y1 - y0 >= 2 {
            if x0 == 0 {
                self.c[midy * GRID_W + x0] =
                    0.5 * (t00 + t10) + (rng.frand() * 2.0 - 1.0) * dt * aspy;
            }
            self.c[midy * GRID_W + x1] = 0.5 * (t01 + t11) + (rng.frand() * 2.0 - 1.0) * dt * aspy;
        }
        if x1 - x0 >= 2 {
            if y0 == 0 {
                self.c[y0 * GRID_W + midx] =
                    0.5 * (t00 + t01) + (rng.frand() * 2.0 - 1.0) * dt * aspx;
            }
            self.c[y1 * GRID_W + midx] = 0.5 * (t10 + t11) + (rng.frand() * 2.0 - 1.0) * dt * aspx;
        }

        if y1 - y0 >= 2 && x1 - x0 >= 2 {
            let t00 = self.c[midy * GRID_W + x0];
            let t01 = self.c[midy * GRID_W + x1];
            let t10 = self.c[y0 * GRID_W + midx];
            let t11 = self.c[y1 * GRID_W + midx];
            self.c[midy * GRID_W + midx] =
                0.25 * (t10 + t11 + t00 + t01) + (rng.frand() * 2.0 - 1.0) * dt;

            self.gen_plasma(x0, midx, y0, midy, dt * 0.5, rng, aspx, aspy);
            self.gen_plasma(midx, x1, y0, midy, dt * 0.5, rng, aspx, aspy);
            self.gen_plasma(x0, midx, midy, y1, dt * 0.5, rng, aspx, aspy);
            self.gen_plasma(midx, x1, midy, y1, dt * 0.5, rng, aspx, aspy);
        }
    }
}

/// Vars mixed `new·mix + old·(1−mix)` with `mix = CosineInterp(progress)`.
const LERP_VARS: &[&str] = &[
    "decay",
    "wave_a",
    "wave_r",
    "wave_g",
    "wave_b",
    "wave_x",
    "wave_y",
    "wave_mystery",
    // wave_mode: exempt (integer)
    "ob_size",
    "ob_r",
    "ob_g",
    "ob_b",
    "ob_a",
    "ib_size",
    "ib_r",
    "ib_g",
    "ib_b",
    "ib_a",
    "mv_x",
    "mv_y",
    "mv_dx",
    "mv_dy",
    "mv_l",
    "mv_r",
    "mv_g",
    "mv_b",
    "mv_a",
    "echo_zoom",
    "echo_alpha",
    "gamma",
];

/// Boolean-ish vars that snap from old to new when `mix` crosses 0.5
/// (`m_fSnapPoint` — always 0.5 for shaderless presets).
const SNAP_VARS: &[&str] = &[
    "echo_orient",
    "wave_usedots",
    "wave_thick",
    "wave_additive",
    "wave_brighten",
    "darken_center",
    "wrap",
    "invert",
    "brighten",
    "darken",
    "solarize",
];

/// Blend everything that does NOT affect pixel motion into `cur`'s vars, so
/// the rest of the frame just reads `cur` (the tail of RunPerFrameEquations).
pub fn mix_vars(cur: &mut Vars, old: &Vars, progress: f64) {
    let mix = cosine_interp(progress);
    let mix2 = 1.0 - mix;
    for name in LERP_VARS {
        let v = cur.get_named(name) * mix + old.get_named(name) * mix2;
        cur.set_named(name, v);
    }
    const SNAP_POINT: f64 = 0.5;
    for name in SNAP_VARS {
        if mix < SNAP_POINT {
            cur.set_named(name, old.get_named(name));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pattern_sweeps_zero_to_one() {
        // Whatever the pattern type, every vertex must start on the old
        // preset (mix 0) and end on the new one (mix 1).
        let mut rng = Rng(0x1234_5678_9abc_def0);
        for _ in 0..12 {
            let p = BlendPattern::randomize(&mut rng, 1.0, 0.75);
            for gy in 0..GRID_H {
                for gx in 0..GRID_W {
                    assert_eq!(p.mix_at(gx, gy, 0.0), 0.0, "start not old at {gx},{gy}");
                    // (1−ε tolerance: a·1 + c reconstructs 1.0 in floats)
                    let end = p.mix_at(gx, gy, 1.0);
                    assert!(end >= 1.0 - 1e-9, "end not new at {gx},{gy}: {end}");
                }
            }
        }
    }

    #[test]
    fn mix_vars_crossfades_and_snaps() {
        let preset_a = crate::preset::parse("fdecay=1.0\nbinvert=0\n");
        let preset_b = crate::preset::parse("fdecay=0.5\nbinvert=1\n");
        let mut old = Vars::new(&preset_a);
        let mut cur = Vars::new(&preset_b);
        old.reset_frame();
        cur.reset_frame();
        // Halfway: cosine mix of 0.5 is 0.5 (± float noise).
        mix_vars(&mut cur, &old, 0.5);
        assert!((cur.get_named("decay") - 0.75).abs() < 1e-9);
        // Early in the blend the old boolean still rules...
        cur.reset_frame();
        mix_vars(&mut cur, &old, 0.1);
        assert_eq!(cur.get_named("invert"), 0.0);
        // ...and past the snap point the new one wins.
        cur.reset_frame();
        mix_vars(&mut cur, &old, 0.6);
        assert_eq!(cur.get_named("invert"), 1.0);
    }
}
