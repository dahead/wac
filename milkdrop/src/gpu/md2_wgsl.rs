//! The WGSL shader ABI for translated MilkDrop 2 preset shaders — the
//! equivalent of the original's `include.fx` + the `LoadShaderFromMemory`
//! wrapping (uniform declarations, samplers, helper functions, and the
//! fragment entry that surrounds the translated `shader_body`).
//!
//! The HLSL→WGSL translator emits only the *body* statements; everything it
//! references (`U.*`, the `tex_*` helpers, `uv`/`uv_orig`/`rad`/`ang`/`ret`)
//! is declared here.

/// Uniform + texture + sampler declarations shared by the warp and comp
/// wrappers. Field order must match `Md2Uniform` in `gpu/md2.rs`.
pub const HEADER: &str = r#"
struct Md2Uniform {
    rand_frame: vec4f,
    rand_preset: vec4f,
    c0: vec4f,   // aspect (x, y, 1/x, 1/y)
    c1: vec4f,   // unused (zeros), like the original
    c2: vec4f,   // time, fps, frame, progress
    c3: vec4f,   // bass, mid, treb, vol (imm_rel)
    c4: vec4f,   // bass_att, mid_att, treb_att, vol_att (avg_rel)
    c5: vec4f,   // blur1 scale,bias ; blur2 scale,bias
    c6: vec4f,   // blur3 scale,bias ; blur1_min, blur1_max
    c7: vec4f,   // texsize (w, h, 1/w, 1/h)
    c8: vec4f,   // roam_cos
    c9: vec4f,   // roam_sin
    c10: vec4f,  // slow_roam_cos
    c11: vec4f,  // slow_roam_sin
    c12: vec4f,  // mip_x, mip_y, mip_avg, 0
    c13: vec4f,  // blur2_min, blur2_max, blur3_min, blur3_max
    shade0: vec4f, // comp hue_shader corners (BL, BR, TL, TR)
    shade1: vec4f,
    shade2: vec4f,
    shade3: vec4f,
    diffuse: vec4f, // vertex diffuse (blend alpha in .w)
    qa: vec4f,
    qb: vec4f,
    qc: vec4f,
    qd: vec4f,
    qe: vec4f,
    qf: vec4f,
    qg: vec4f,
    qh: vec4f,
    ts_noise_lq: vec4f,
    ts_noise_lq_lite: vec4f,
    ts_noise_mq: vec4f,
    ts_noise_hq: vec4f,
    ts_noisevol_lq: vec4f,
    ts_noisevol_hq: vec4f,
    rot_s1: mat4x4f,
    rot_s2: mat4x4f,
    rot_s3: mat4x4f,
    rot_s4: mat4x4f,
    rot_d1: mat4x4f,
    rot_d2: mat4x4f,
    rot_d3: mat4x4f,
    rot_d4: mat4x4f,
    rot_f1: mat4x4f,
    rot_f2: mat4x4f,
    rot_f3: mat4x4f,
    rot_f4: mat4x4f,
    rot_vf1: mat4x4f,
    rot_vf2: mat4x4f,
    rot_vf3: mat4x4f,
    rot_vf4: mat4x4f,
    rot_uf1: mat4x4f,
    rot_uf2: mat4x4f,
    rot_uf3: mat4x4f,
    rot_uf4: mat4x4f,
    rot_rand1: mat4x4f,
    rot_rand2: mat4x4f,
    rot_rand3: mat4x4f,
    rot_rand4: mat4x4f,
};
@group(0) @binding(0) var<uniform> U: Md2Uniform;
@group(0) @binding(1) var t_main: texture_2d<f32>;
@group(0) @binding(2) var s_fc: sampler;
@group(0) @binding(3) var s_pc: sampler;
@group(0) @binding(4) var s_fw: sampler;
@group(0) @binding(5) var s_pw: sampler;
@group(0) @binding(6) var t_noise_lq: texture_2d<f32>;
@group(0) @binding(7) var t_noise_lq_lite: texture_2d<f32>;
@group(0) @binding(8) var t_noise_mq: texture_2d<f32>;
@group(0) @binding(9) var t_noise_hq: texture_2d<f32>;
@group(0) @binding(10) var t_noisevol_lq: texture_3d<f32>;
@group(0) @binding(11) var t_noisevol_hq: texture_3d<f32>;
@group(0) @binding(12) var t_blur1: texture_2d<f32>;
@group(0) @binding(13) var t_blur2: texture_2d<f32>;
@group(0) @binding(14) var t_blur3: texture_2d<f32>;

// tex2D(sampler_XX, uv) equivalents — one helper per texture/sampler combo
// the translator can emit. Noise and blur sample like the original binds
// them (noise: bilinear wrap; blur: bilinear clamp).
fn tex_main(uv: vec2f) -> vec4f { return textureSampleLevel(t_main, s_fc, uv, 0.0); }
fn tex_main_pc(uv: vec2f) -> vec4f { return textureSampleLevel(t_main, s_pc, uv, 0.0); }
fn tex_main_fw(uv: vec2f) -> vec4f { return textureSampleLevel(t_main, s_fw, uv, 0.0); }
fn tex_main_pw(uv: vec2f) -> vec4f { return textureSampleLevel(t_main, s_pw, uv, 0.0); }
fn tex_noise_lq(uv: vec2f) -> vec4f { return textureSampleLevel(t_noise_lq, s_fw, uv, 0.0); }
fn tex_noise_lq_lite(uv: vec2f) -> vec4f { return textureSampleLevel(t_noise_lq_lite, s_fw, uv, 0.0); }
fn tex_noise_mq(uv: vec2f) -> vec4f { return textureSampleLevel(t_noise_mq, s_fw, uv, 0.0); }
fn tex_noise_hq(uv: vec2f) -> vec4f { return textureSampleLevel(t_noise_hq, s_fw, uv, 0.0); }
fn tex_noisevol_lq(uvw: vec3f) -> vec4f { return textureSampleLevel(t_noisevol_lq, s_fw, uvw, 0.0); }
fn tex_noisevol_hq(uvw: vec3f) -> vec4f { return textureSampleLevel(t_noisevol_hq, s_fw, uvw, 0.0); }
fn tex_blur1(uv: vec2f) -> vec4f { return textureSampleLevel(t_blur1, s_fc, uv, 0.0); }
fn tex_blur2(uv: vec2f) -> vec4f { return textureSampleLevel(t_blur2, s_fc, uv, 0.0); }
fn tex_blur3(uv: vec2f) -> vec4f { return textureSampleLevel(t_blur3, s_fc, uv, 0.0); }
// GetBlurN with the progressive scale/bias unpacking.
fn get_blur1(uv: vec2f) -> vec3f { return tex_blur1(uv).xyz * U.c5.x + vec3f(U.c5.y); }
fn get_blur2(uv: vec2f) -> vec3f { return tex_blur2(uv).xyz * U.c5.z + vec3f(U.c5.w); }
fn get_blur3(uv: vec2f) -> vec3f { return tex_blur3(uv).xyz * U.c6.x + vec3f(U.c6.y); }
fn lum(v: vec3f) -> f32 { return dot(v, vec3f(0.32, 0.49, 0.29)); }
"#;

/// The warp fragment wrapper: the mesh hands over the warped `uv`; `uv_orig`
/// derives from the vertex NDC; `rad`/`ang` are computed per pixel (the
/// original interpolates the mesh's per-vertex values — per-pixel is the
/// limit of that approximation).
pub const WARP_WRAP: &str = r#"
struct WVOut {
    @builtin(position) pos: vec4f,
    @location(0) uv_warp: vec2f,
    @location(1) uv_orig: vec2f,
    @location(2) valpha: f32,
};

@vertex
fn vs_main(@location(0) pos: vec2f, @location(1) uv: vec2f, @location(2) alpha: f32) -> WVOut {
    var o: WVOut;
    o.pos = vec4f(pos, 0.0, 1.0);
    o.uv_warp = uv;
    o.uv_orig = vec2f(pos.x * 0.5 + 0.5, -pos.y * 0.5 + 0.5);
    o.valpha = alpha;
    return o;
}

@fragment
fn fs_main(in: WVOut) -> @location(0) vec4f {
    // The engine bakes the CPU rasterizer's half-texel offset into the mesh
    // UVs; GPU interpolation already lands on texel centers, so undo it.
    // All mutable: HLSL shader params are value copies presets may write.
    var uv = in.uv_warp - 0.5 * U.c7.zw;
    var uv_orig = in.uv_orig;
    let xn = uv_orig.x * 2.0 - 1.0;
    let yu = 1.0 - 2.0 * uv_orig.y;
    var rad = length(vec2f(xn * U.c0.x, yu * U.c0.y));
    var ang = atan2(yu * U.c0.y, xn * U.c0.x);
    var ret = vec3f(0.0);
//__BODY__
    return vec4f(ret, in.valpha * U.diffuse.w);
}
"#;

/// The comp fragment wrapper. Driven by a vertex buffer (fullscreen quad
/// normally; the per-vertex-alpha blend grid during a dual-preset soft cut);
/// `hue_shader` interpolates the four corner colors like the original's
/// comp-mesh vertex colors.
pub const COMP_WRAP: &str = r#"
struct CVOut {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
    @location(1) valpha: f32,
};

@vertex
fn vs_main(@location(0) pos: vec2f, @location(1) alpha: f32) -> CVOut {
    var o: CVOut;
    o.pos = vec4f(pos, 0.0, 1.0);
    o.uv = vec2f(pos.x * 0.5 + 0.5, 0.5 - pos.y * 0.5);
    o.valpha = alpha;
    return o;
}

@fragment
fn fs_main(in: CVOut) -> @location(0) vec4f {
    // All mutable: HLSL shader params are value copies presets may write.
    var uv = in.uv;
    var uv_orig = in.uv;
    let xn = uv.x * 2.0 - 1.0;
    let yu = 1.0 - 2.0 * uv.y;
    var rad = length(vec2f(xn * U.c0.x, yu * U.c0.y));
    var ang = atan2(yu * U.c0.y, xn * U.c0.x);
    let yfrac = 1.0 - uv.y;
    var hue_shader = (U.shade0.xyz * uv.x * yfrac
        + U.shade1.xyz * (1.0 - uv.x) * yfrac
        + U.shade2.xyz * uv.x * (1.0 - yfrac)
        + U.shade3.xyz * (1.0 - uv.x) * (1.0 - yfrac));
    var ret = vec3f(0.0);
//__BODY__
    return vec4f(ret, in.valpha * U.diffuse.w);
}
"#;

/// Assemble a complete WGSL module from a translated body. A leading
/// `//__FNS__ … //__ENDFNS__` block (user helper functions) is hoisted to
/// module scope between the header and the wrapper. `n_custom` custom
/// preset textures get group-1 declarations (`CT` texsizes + `t_cust<i>`).
pub fn assemble(warp: bool, body: &str, n_custom: usize) -> String {
    let wrap = if warp { WARP_WRAP } else { COMP_WRAP };
    let (fns, body) = match body
        .strip_prefix("//__FNS__\n")
        .and_then(|rest| rest.split_once("//__ENDFNS__\n"))
    {
        Some((f, b)) => (f, b),
        None => ("", body),
    };
    let mut custom = String::new();
    if n_custom > 0 {
        custom.push_str(&format!(
            "@group(1) @binding(0) var<uniform> CT: array<vec4f, {}>;\n",
            crate::hlsl::MAX_CUSTOM_TEXS
        ));
        for i in 0..n_custom {
            custom.push_str(&format!(
                "@group(1) @binding({}) var t_cust{i}: texture_2d<f32>;\n",
                i + 1
            ));
        }
    }
    // Indent the body for readability in error messages.
    let indented: String = body.lines().map(|l| format!("    {l}\n")).collect();
    format!(
        "{HEADER}{custom}{fns}{}",
        wrap.replace("//__BODY__\n", &indented)
    )
}
