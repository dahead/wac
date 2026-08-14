//! MilkDrop 2 preset state and per-frame shader inputs — the CPU side of the
//! MD2 shader pipeline. Holds the raw HLSL text (translated by the GPU
//! backend), the per-preset randomizations (`rand_preset`, the 20 rotation
//! bases/speeds/translations of `RandomizePresetVars`), and builds the
//! per-frame values `ApplyShaderParams` uploads (q vars, blur ranges, roam
//! clocks, rotation matrices).

// The original uses sloppy 6.28 literals rather than 2π — kept for fidelity.
#![allow(clippy::approx_constant)]

use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};

use crate::blend::Rng;
use crate::preset::MilkPreset;

/// Per-preset MD2 state, created at preset load (`None` for MD1 presets).
#[derive(Debug)]
pub struct Md2Preset {
    /// Unique per load — the GPU backend caches compiled pipelines by this.
    pub id: u64,
    pub warp_text: String,
    pub comp_text: String,
    pub warp_ps: i32,
    pub comp_ps: i32,
    /// `m_rand_preset` — random float4, fixed for the preset's lifetime.
    pub rand_preset: [f32; 4],
    /// `RandomizePresetVars`: 20 sets of (rot_base, rot_speed, xlate).
    pub rot_base: [[f32; 3]; 20],
    pub rot_speed: [[f32; 3]; 20],
    pub xlate: [[f32; 3]; 20],
    /// Highest blur level the shader text references (0..3) — drives how
    /// many blur passes run (`m_nHighestBlurTexUsedThisFrame`).
    pub blur_levels: u32,
}

impl Md2Preset {
    /// Build from a parsed preset, or `None` when it has no MD2 shaders.
    pub fn from_preset(preset: &MilkPreset, rng: &mut Rng) -> Option<Arc<Self>> {
        let (warp_ps, comp_ps) = preset.ps_versions();
        let has_warp = warp_ps > 0 && !preset.warp_shader.trim().is_empty();
        let has_comp = comp_ps > 0 && !preset.comp_shader.trim().is_empty();
        if !has_warp && !has_comp {
            return None;
        }
        static NEXT_ID: AtomicU64 = AtomicU64::new(1);
        let mut frand = || (rng.next_u64() % 10_000) as f32 / 10_000.0;
        let rand_preset = [frand(), frand(), frand(), frand()];
        let mut rot_base = [[0f32; 3]; 20];
        let mut rot_speed = [[0f32; 3]; 20];
        let mut xlate = [[0f32; 3]; 20];
        for k in 0..20 {
            // The original's speed ramp: slow for the first banks, fast for
            // the last (0.9 * (k/8)^3.2).
            let rot_mult = 0.9 * (k as f32 / 8.0).powf(3.2);
            for c in 0..3 {
                xlate[k][c] = frand() * 2.0 - 1.0;
                rot_base[k][c] = frand() * 6.28;
                rot_speed[k][c] = (frand() * 2.0 - 1.0) * rot_mult;
            }
        }
        let warp_text = if has_warp {
            preset.warp_shader.clone()
        } else {
            String::new()
        };
        let comp_text = if has_comp {
            preset.comp_shader.clone()
        } else {
            String::new()
        };
        let blur_levels = blur_levels_used(&warp_text, &comp_text);
        Some(Arc::new(Self {
            id: NEXT_ID.fetch_add(1, Ordering::Relaxed),
            warp_text,
            comp_text,
            warp_ps,
            comp_ps,
            rand_preset,
            rot_base,
            rot_speed,
            xlate,
            blur_levels,
        }))
    }
}

/// Everything the GPU backend needs to run the MD2 shaders for one frame.
#[derive(Debug, Clone)]
pub struct Md2Frame {
    pub preset: Arc<Md2Preset>,
    /// `q1..q32` post-`per_frame`.
    pub q: [f32; 32],
    /// Sanitized blur ranges (`GetSafeBlurMinMax`).
    pub blur_min: [f32; 3],
    pub blur_max: [f32; 3],
    pub edge_darken: f32,
    pub rand_frame: [f32; 4],
    /// `time_since_preset_start_wrapped` (wraps at 10000s for fp precision).
    pub time_wrapped: f32,
    /// Global engine time (drives roam + rotation matrices).
    pub time_global: f32,
    pub fps: f32,
    pub frame: f32,
    pub progress: f32,
    /// bass/mid/treb imm_rel and avg_rel (vol derives like the original).
    pub imm_rel: [f32; 3],
    pub avg_rel: [f32; 3],
    /// The 24 rotation matrices (20 animated + 4 fully random per frame),
    /// D3DX row-major layout.
    pub rot: Box<[[f32; 16]; 24]>,
}

/// How many blur levels the shader text references (0..3) — a text scan,
/// the original's constant-table reflection equivalent.
pub fn blur_levels_used(warp_text: &str, comp_text: &str) -> u32 {
    let mut n = 0;
    for t in [warp_text, comp_text] {
        for (level, needles) in [
            (1, &["GetBlur1", "sampler_blur1"][..]),
            (2, &["GetBlur2", "sampler_blur2"][..]),
            (3, &["GetBlur3", "sampler_blur3"][..]),
        ] {
            if needles.iter().any(|s| t.contains(s)) {
                n = n.max(level);
            }
        }
    }
    n
}

/// `GetSafeBlurMinMax`: clamp the per-frame blur ranges so precision isn't
/// wasted in later passes (each range must nest inside the previous one).
pub fn safe_blur_min_max(raw_min: [f32; 3], raw_max: [f32; 3]) -> ([f32; 3], [f32; 3]) {
    let mut bmin = raw_min;
    let mut bmax = raw_max;
    const FMIN_DIST: f32 = 0.1;
    // note: the original sets BOTH ends to avg - dist/2 (not ±) — kept as-is.
    let fix = |mn: &mut f32, mx: &mut f32| {
        if *mx - *mn < FMIN_DIST {
            let avg = (*mn + *mx) * 0.5;
            *mn = avg - FMIN_DIST * 0.5;
            *mx = avg - FMIN_DIST * 0.5;
        }
    };
    fix(&mut bmin[0], &mut bmax[0]);
    bmax[1] = bmax[1].min(bmax[0]);
    bmin[1] = bmin[1].max(bmin[0]);
    fix(&mut bmin[1], &mut bmax[1]);
    bmax[2] = bmax[2].min(bmax[1]);
    bmin[2] = bmin[2].max(bmin[1]);
    fix(&mut bmin[2], &mut bmax[2]);
    (bmin, bmax)
}

// --- D3DX-style row-major matrix math (row vectors: v' = v·M) -------------

fn mat_identity() -> [f32; 16] {
    let mut m = [0f32; 16];
    m[0] = 1.0;
    m[5] = 1.0;
    m[10] = 1.0;
    m[15] = 1.0;
    m
}

fn mat_rot_x(a: f32) -> [f32; 16] {
    let (s, c) = a.sin_cos();
    let mut m = mat_identity();
    m[5] = c;
    m[6] = s;
    m[9] = -s;
    m[10] = c;
    m
}

fn mat_rot_y(a: f32) -> [f32; 16] {
    let (s, c) = a.sin_cos();
    let mut m = mat_identity();
    m[0] = c;
    m[2] = -s;
    m[8] = s;
    m[10] = c;
    m
}

fn mat_rot_z(a: f32) -> [f32; 16] {
    let (s, c) = a.sin_cos();
    let mut m = mat_identity();
    m[0] = c;
    m[1] = s;
    m[4] = -s;
    m[5] = c;
    m
}

fn mat_translate(x: f32, y: f32, z: f32) -> [f32; 16] {
    let mut m = mat_identity();
    m[12] = x;
    m[13] = y;
    m[14] = z;
    m
}

/// Row-major multiply, D3DX argument order: `out = a · b`.
fn mat_mul(a: &[f32; 16], b: &[f32; 16]) -> [f32; 16] {
    let mut o = [0f32; 16];
    for r in 0..4 {
        for c in 0..4 {
            let mut s = 0.0;
            for k in 0..4 {
                s += a[r * 4 + k] * b[k * 4 + c];
            }
            o[r * 4 + c] = s;
        }
    }
    o
}

/// One `ApplyShaderParams` rotation matrix: rotX·translate·rotZ·rotY.
fn rot_matrix(base: [f32; 3], speed: [f32; 3], xlate: [f32; 3], time: f32) -> [f32; 16] {
    let mx = mat_rot_x(base[0] + speed[0] * time);
    let my = mat_rot_y(base[1] + speed[1] * time);
    let mz = mat_rot_z(base[2] + speed[2] * time);
    let mxl = mat_translate(xlate[0], xlate[1], xlate[2]);
    mat_mul(&mat_mul(&mat_mul(&mx, &mxl), &mz), &my)
}

/// Build the 24 per-frame matrices: 20 animated from the preset's random
/// bases, then 4 completely random each frame.
pub fn rot_matrices(p: &Md2Preset, time: f32, rng: &mut Rng) -> Box<[[f32; 16]; 24]> {
    let mut out = Box::new([[0f32; 16]; 24]);
    for i in 0..20 {
        out[i] = rot_matrix(p.rot_base[i], p.rot_speed[i], p.xlate[i], time);
    }
    let mut frand = || (rng.next_u64() % 10_000) as f32 / 10_000.0;
    for i in 20..24 {
        let base = [frand() * 6.28, frand() * 6.28, frand() * 6.28];
        let xlate = [frand(), frand(), frand()];
        out[i] = rot_matrix(base, [0.0; 3], xlate, 0.0);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn blur_ranges_nest() {
        let (mn, mx) = safe_blur_min_max([0.0, 0.2, 0.1], [1.0, 0.9, 0.95]);
        assert!(mx[1] <= mx[0] && mn[1] >= mn[0]);
        assert!(mx[2] <= mx[1] && mn[2] >= mn[1]);
    }

    #[test]
    fn degenerate_blur_range_gets_pushed_apart() {
        let (mn, mx) = safe_blur_min_max([0.5, 0.0, 0.0], [0.5, 1.0, 1.0]);
        // Both ends land on avg - 0.05 (the original's quirk, kept).
        assert!((mn[0] - 0.45).abs() < 1e-6);
        assert!((mx[0] - 0.45).abs() < 1e-6);
    }

    #[test]
    fn md1_preset_has_no_md2_state() {
        let p = crate::preset::parse("fdecay=0.98\n");
        let mut rng = Rng(1);
        assert!(Md2Preset::from_preset(&p, &mut rng).is_none());
    }

    #[test]
    fn md2_preset_parses_shader_blocks() {
        let p = crate::preset::parse(
            "MILKDROP_PRESET_VERSION=201\n\
             PSVERSION=2\n\
             PSVERSION_WARP=2\n\
             PSVERSION_COMP=2\n\
             warp_1=`shader_body\n\
             warp_2=`{\n\
             warp_3=`  ret = tex2D(sampler_main, uv).xyz;\n\
             warp_4=`}\n\
             comp_1=`shader_body\n\
             comp_2=`{\n\
             comp_3=`  ret = GetPixel(uv);\n\
             comp_4=`}\n",
        );
        assert_eq!(p.ps_versions(), (2, 2));
        assert!(p.warp_shader.contains("shader_body"));
        assert!(p.comp_shader.contains("GetPixel"));
        let mut rng = Rng(7);
        let md2 = Md2Preset::from_preset(&p, &mut rng).unwrap();
        assert!(md2.warp_ps == 2 && md2.comp_ps == 2);
        // Later banks spin faster than earlier ones (the 0.9·(k/8)^3.2 ramp).
        let s = |k: usize| {
            md2.rot_speed[k]
                .iter()
                .map(|v| v.abs())
                .fold(0f32, f32::max)
        };
        assert!(s(19) > s(1));
    }
}
