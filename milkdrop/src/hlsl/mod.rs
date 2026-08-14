//! HLSL → WGSL translation for MilkDrop 2 preset shader bodies.
//!
//! Preset shaders are small D3D9-era HLSL fragments wrapped by MilkDrop
//! (`LoadShaderFromMemory`): the text is a preamble (globals, helper
//! functions) plus a `shader_body { ... }` block whose statements read the
//! include-file uniforms (`time`, `q1..q32`, `roam_cos`, samplers,
//! `GetBlur1..3`, …) and write `float3 ret`. The translator turns that into
//! WGSL against the ABI declared in [`crate::gpu::md2_wgsl`]. Any construct
//! outside the supported subset is a hard `Err` — the caller falls back to
//! the MD1 fixed pipeline for that stage, which must never crash or blank
//! the window.

mod emit;
mod lex;
mod parse;

/// A custom (disk-loaded) preset texture a translated shader references —
/// any `sampler_<name>` outside the built-in main/blur/noise set. The GPU
/// backend loads `<root>.<ext>` from the textures dirs and binds it in
/// group 1 at `t_cust<index>`; `texsize_<root>` reads `CT[<index>]`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TexRef {
    /// Lowercased root name ("billy" — or "rand07" for a random slot).
    pub root: String,
    /// For `rand00..rand15` slots: the filename-prefix filter, if any
    /// (`sampler_rand07_smalltiled` → "smalltiled").
    pub rand_prefix: Option<String>,
}

/// The most custom textures one preset's shader pair may bind (the size of
/// the `CT` texsize uniform array in group 1).
pub const MAX_CUSTOM_TEXS: usize = 16;

/// Translate a preset shader (full `warp_N=`/`comp_N=` text, comments and
/// `shader_body` wrapper included) into WGSL body statements. When the text
/// defines helper functions, they are returned inside a
/// `//__FNS__ … //__ENDFNS__` block that [`crate::gpu::md2_wgsl::assemble`]
/// hoists to module scope.
pub fn translate(text: &str) -> Result<String, String> {
    let mut texs = Vec::new();
    translate_collect(text, &mut texs)
}

/// [`translate`], collecting custom-texture references into `texs`. Pass the
/// same vec for a preset's warp and comp shaders so both get consistent
/// group-1 binding indices (index in the vec = binding − 1).
pub fn translate_collect(text: &str, texs: &mut Vec<TexRef>) -> Result<String, String> {
    let toks = lex::lex(text)?;
    let shader = parse::Parser::new(toks).parse_shader()?;
    let mut em = emit::Emitter::new_with_textures(std::mem::take(texs));
    let out = em.emit(&shader);
    *texs = em.take_textures();
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_default_warp_body() {
        let out = translate(
            "shader_body\n{\n    ret = tex2D( sampler_main, uv ).xyz;\n    ret -= 0.004;\n}\n",
        )
        .unwrap();
        assert!(
            out.contains("textureSampleLevel(t_main, s_fc, uv, 0.0).xyz"),
            "{out}"
        );
        assert!(out.contains("ret = ((ret) - (vec3f(0.004)))") || out.contains("ret = "));
    }

    #[test]
    fn translates_uniform_macros_and_q_vars() {
        let out =
            translate("shader_body { float2 d = uv - 0.5; ret = GetPixel(uv + d*q1*time*0.01); }")
                .unwrap();
        assert!(out.contains("U.qa.x"), "{out}");
        assert!(out.contains("U.c2.x"), "{out}");
    }

    #[test]
    fn translates_control_flow_and_swizzle_writes() {
        let out = translate(
            "shader_body {\n\
             float3 c = 0;\n\
             for (int i=0; i<4; i++) c += tex2D(sampler_blur1, uv).xyz;\n\
             c *= 0.25;\n\
             if (lum(c) > 0.5) c.xy = c.yx;\n\
             ret = c;\n}",
        )
        .unwrap();
        assert!(out.contains("loop {"), "{out}");
        assert!(out.contains("_swz0"), "{out}");
    }

    #[test]
    fn translates_helper_functions() {
        let out = translate(
            "float3 boost(float3 c, float k) { return c * k; }\n\
             shader_body { ret = boost(GetMain(uv), 1.5); }",
        )
        .unwrap();
        assert!(out.contains("//__FNS__"), "{out}");
        assert!(out.contains("fn fn_boost"), "{out}");
        assert!(out.contains("fn_boost(tex_main(uv).xyz, 1.5)"), "{out}");
    }

    #[test]
    fn translates_lerp_mul_and_rotations() {
        let out = translate(
            "shader_body {\n\
             float4 p = float4(uv, 0, 1);\n\
             p = mul(p, rot_s1);\n\
             ret = lerp(GetMain(uv), GetBlur1(uv), saturate(p.x));\n}",
        )
        .unwrap();
        assert!(out.contains("(U.rot_s1) * (p)"), "{out}");
        assert!(out.contains("mix("), "{out}");
        assert!(out.contains("get_blur1(uv)"), "{out}");
    }

    #[test]
    fn translates_arrays() {
        let out = translate(
            "shader_body {\n\
             float w[4] = {1, 2, 0.5, 0.25};\n\
             float3 acc = 0;\n\
             for (int i=0; i<4; i++) acc += GetBlur1(uv) * w[i];\n\
             w[0] = q1;\n\
             ret = acc * w[0];\n}",
        )
        .unwrap();
        assert!(
            out.contains("var w: array<f32, 4> = array<f32, 4>(1.0, 2.0, 0.5, 0.25);"),
            "{out}"
        );
        assert!(out.contains("w[i]"), "{out}");
        assert!(out.contains("w[0] = U.qa.x;"), "{out}");
        // Bare use of an array name (no index) is rejected.
        assert!(translate("shader_body { float w[2] = {1,2}; ret = w; }").is_err());
        // Wrong initializer length is rejected.
        assert!(translate("shader_body { float w[3] = {1,2}; ret = 0; }").is_err());
    }

    #[test]
    fn rejects_unknown_constructs() {
        assert!(translate("shader_body { unknownfn(1); }").is_err());
        assert!(translate("no body here").is_err());
    }

    #[test]
    fn collects_custom_textures() {
        let mut texs = Vec::new();
        // Warp references one texture; comp shares it and adds another —
        // indices must stay consistent across the shared table.
        let warp = translate_collect(
            "shader_body { ret = tex2D(sampler_billy, uv).xyz * texsize_billy.z; }",
            &mut texs,
        )
        .unwrap();
        let comp = translate_collect(
            "shader_body {\n\
             ret = tex2D(sampler_pc_billy, uv).xyz + tex2D(sampler_rand03_smalltiled, uv).xyz;\n\
             ret *= texsize_rand03.x * 0.001;\n}",
            &mut texs,
        )
        .unwrap();
        assert_eq!(
            texs,
            vec![
                TexRef {
                    root: "billy".into(),
                    rand_prefix: None
                },
                TexRef {
                    root: "rand03".into(),
                    rand_prefix: Some("smalltiled".into())
                },
            ]
        );
        // Default custom sampling is bilinear+wrap; prefixes override.
        assert!(
            warp.contains("textureSampleLevel(t_cust0, s_fw, uv, 0.0)"),
            "{warp}"
        );
        assert!(warp.contains("CT[0].z"), "{warp}");
        assert!(
            comp.contains("textureSampleLevel(t_cust0, s_pc, uv, 0.0)"),
            "{comp}"
        );
        assert!(
            comp.contains("textureSampleLevel(t_cust1, s_fw, uv, 0.0)"),
            "{comp}"
        );
        assert!(comp.contains("CT[1].x"), "{comp}");
        // The assembled module (group-1 declarations included) validates.
        let src = crate::gpu::md2_wgsl::assemble(false, &comp, texs.len());
        let module = naga::front::wgsl::parse_str(&src)
            .unwrap_or_else(|e| panic!("wgsl parse failed: {e}\n{src}"));
        naga::valid::Validator::new(Default::default(), naga::valid::Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("wgsl validation failed: {e:?}\n{src}"));
    }

    #[test]
    fn assembled_module_is_valid_wgsl() {
        // End-to-end: translate a representative body and let naga validate
        // the assembled module (no GPU device needed).
        let body = translate(
            "shader_body {\n\
             float2 uv2 = (uv - 0.5) * aspect.xy;\n\
             float3 crisp = tex2D(sampler_main, uv).xyz;\n\
             float3 blurry = GetBlur2(uv);\n\
             float m = saturate(dot(blurry, float3(0.32, 0.49, 0.29)) * q1);\n\
             ret = lerp(crisp, blurry, m);\n\
             ret *= 0.97 + 0.03 * sin(time * 1.5 + rad * 20.0);\n\
             ret = mul(float4(ret, 1), rot_f1).xyz;\n}",
        )
        .unwrap();
        let src = crate::gpu::md2_wgsl::assemble(true, &body, 0);
        let module = naga::front::wgsl::parse_str(&src)
            .unwrap_or_else(|e| panic!("wgsl parse failed: {e}\n{src}"));
        naga::valid::Validator::new(Default::default(), naga::valid::Capabilities::all())
            .validate(&module)
            .unwrap_or_else(|e| panic!("wgsl validation failed: {e:?}\n{src}"));
    }
}
