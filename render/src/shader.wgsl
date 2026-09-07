struct VsOut {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
    // Position within the canvas (0..1), for sampling the region mask.
    @location(2) canvas_uv: vec2<f32>,
};

@vertex
fn vs_main(
    @location(0) pos: vec2<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
) -> VsOut {
    var out: VsOut;
    out.clip = vec4<f32>(pos, 0.0, 1.0);
    out.uv = uv;
    out.color = color;
    // Clip space spans the whole canvas, so it maps straight onto the mask.
    out.canvas_uv = vec2<f32>(pos.x * 0.5 + 0.5, 0.5 - pos.y * 0.5);
    return out;
}

@group(0) @binding(0) var tex: texture_2d<f32>;
@group(0) @binding(1) var samp: sampler;
// Window-shape coverage; bound (in group 1) only by the masking pipeline.
@group(1) @binding(0) var mask_tex: texture_2d<f32>;

@fragment
fn fs_main(in: VsOut) -> @location(0) vec4<f32> {
    return textureSample(tex, samp, in.uv) * in.color;
}

// Sprite draw multiplied by the region coverage mask: pixels outside the window
// polygon (mask alpha 0) become fully transparent.
@fragment
fn fs_mask(in: VsOut) -> @location(0) vec4<f32> {
    let cover = textureSample(mask_tex, samp, in.canvas_uv).a;
    return textureSample(tex, samp, in.uv) * in.color * cover;
}
