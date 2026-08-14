//! HLSL → WGSL translation for MilkDrop 2 preset shader bodies.
//!
//! Preset shaders are small D3D9-era HLSL fragments wrapped by MilkDrop
//! (`LoadShaderFromMemory`): the text contains a `shader_body { ... }` block
//! whose statements read the include-file uniforms (`time`, `q1..q32`,
//! `roam_cos`, samplers, `GetBlur1..3`, …) and write `float3 ret`. The
//! translator turns those statements into WGSL against the ABI declared in
//! [`crate::gpu::md2_wgsl`]. Any construct outside the supported subset is a
//! hard `Err` — the caller falls back to the MD1 fixed pipeline for that
//! stage, which must never crash or blank the window.

/// Translate a preset shader (full `warp_N=`/`comp_N=` text, comments and
/// `shader_body` wrapper included) into WGSL body statements.
pub fn translate(_text: &str) -> Result<String, String> {
    Err("HLSL translation not implemented yet".into())
}
