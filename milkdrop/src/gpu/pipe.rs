//! wgpu pipeline + shader construction for the MilkDrop GPU backend. The
//! WGSL here reproduces the fixed-function MD1 pipeline (warp/decay resample,
//! geometry with alpha/additive blending, the ShowToUser composite); the MD2
//! phase swaps the warp/composite fragment bodies for translated preset
//! shaders.

/// The internal feedback-canvas format (raw bytes, like the CPU `0x00RRGGBB`
/// framebuffer — deliberately non-sRGB so both backends see the same values).
pub const CANVAS_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

pub const WARP_WGSL: &str = r#"
struct WarpUniform {
    decay: f32,
    half_u: f32,
    half_v: f32,
    _pad: f32,
};
@group(0) @binding(0) var t: texture_2d<f32>;
@group(0) @binding(1) var s: sampler;
@group(0) @binding(2) var<uniform> u: WarpUniform;

struct VOut {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
};

@vertex
fn vs_main(@location(0) pos: vec2f, @location(1) uv: vec2f) -> VOut {
    var out: VOut;
    out.pos = vec4f(pos, 0.0, 1.0);
    out.uv = uv;
    return out;
}

@fragment
fn fs_main(in: VOut) -> @location(0) vec4f {
    // The engine's UVs carry the CPU rasterizer's half-texel offset; GPU
    // interpolation already lands on texel centers, so undo it here.
    let uv = in.uv - vec2f(u.half_u, u.half_v);
    let c = textureSampleLevel(t, s, uv, 0.0);
    return vec4f(c.rgb * u.decay, 1.0);
}
"#;

pub const GEOM_WGSL: &str = r#"
struct VOut {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
    @location(1) color: vec4f,
};

@vertex
fn vs_main(@location(0) pos: vec2f, @location(1) uv: vec2f, @location(2) color: vec4f) -> VOut {
    var out: VOut;
    out.pos = vec4f(pos, 0.0, 1.0);
    out.uv = uv;
    out.color = color;
    return out;
}

@fragment
fn fs_plain(in: VOut) -> @location(0) vec4f {
    return in.color;
}

@group(0) @binding(0) var t: texture_2d<f32>;
@group(0) @binding(1) var s: sampler;

@fragment
fn fs_tex(in: VOut) -> @location(0) vec4f {
    // D3D modulate: texture x diffuse.
    let tc = textureSampleLevel(t, s, in.uv, 0.0);
    return vec4f(tc.rgb * in.color.rgb, in.color.a);
}
"#;

pub const COMP_WGSL: &str = r#"
struct CompUniform {
    // fShader corner colors: BL, BR, TL, TR (all-ones when inactive).
    shade0: vec4f,
    shade1: vec4f,
    shade2: vec4f,
    shade3: vec4f,
    echo_alpha: f32,
    echo_zoom: f32,
    echo_orient: f32,
    gamma: f32,
    // bit0 brighten, bit1 darken, bit2 solarize, bit3 invert.
    flags: u32,
    dim: f32,
    _p0: f32,
    _p1: f32,
};
@group(0) @binding(0) var t: texture_2d<f32>;
@group(0) @binding(1) var s: sampler;
@group(0) @binding(2) var<uniform> u: CompUniform;

struct VOut {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
};

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VOut {
    // Fullscreen triangle; uv v=0 at the top row.
    let xy = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    var out: VOut;
    out.pos = vec4f(xy * 2.0 - 1.0, 0.0, 1.0);
    out.uv = vec2f(xy.x, 1.0 - xy.y);
    return out;
}

@fragment
fn fs_main(in: VOut) -> @location(0) vec4f {
    var c = textureSampleLevel(t, s, in.uv, 0.0).rgb;

    // Video echo: a zoomed/flipped second layer mixed by echo_alpha.
    var uv2 = 0.5 + (in.uv - 0.5) / u.echo_zoom;
    let orient = u32(u.echo_orient);
    if ((orient & 1u) == 1u) { uv2.x = 1.0 - uv2.x; }
    if (orient >= 2u) { uv2.y = 1.0 - uv2.y; }
    let e = textureSampleLevel(t, s, uv2, 0.0).rgb;
    c = mix(c, e, clamp(u.echo_alpha, 0.0, 1.0));

    // fShader corner wash (bilinear corner interpolation; rows are B/T).
    let ty = 1.0 - in.uv.y;
    let bot = mix(u.shade0.rgb, u.shade1.rgb, in.uv.x);
    let top = mix(u.shade2.rgb, u.shade3.rgb, in.uv.x);
    c = c * mix(bot, top, ty);

    // Gamma as a saturating multiply, then the blend-mode post filters.
    c = min(c * u.gamma, vec3f(1.0));
    if ((u.flags & 1u) != 0u) { c = 1.0 - (1.0 - c) * (1.0 - c); }
    if ((u.flags & 2u) != 0u) { c = c * c; }
    if ((u.flags & 4u) != 0u) { c = min(c * (1.0 - c) * 2.0, vec3f(1.0)); }
    if ((u.flags & 8u) != 0u) { c = 1.0 - c; }
    return vec4f(c * u.dim, 1.0);
}
"#;

pub const OVERLAY_WGSL: &str = r#"
@group(0) @binding(0) var t: texture_2d<f32>;
@group(0) @binding(1) var s: sampler;

struct VOut {
    @builtin(position) pos: vec4f,
    @location(0) uv: vec2f,
};

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VOut {
    let xy = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    var out: VOut;
    out.pos = vec4f(xy * 2.0 - 1.0, 0.0, 1.0);
    out.uv = vec2f(xy.x, 1.0 - xy.y);
    return out;
}

@fragment
fn fs_main(in: VOut) -> @location(0) vec4f {
    // Premultiplied output: overlay content replaces, empty pixels darken
    // the frame to 30% (the picker's background dim), in one pass.
    let c = textureSampleLevel(t, s, in.uv, 0.0);
    return vec4f(c.rgb * c.a, max(c.a, 0.70));
}

@fragment
fn fs_toast(in: VOut) -> @location(0) vec4f {
    // Content-only variant (the preset-name toast): no full-frame dim.
    let c = textureSampleLevel(t, s, in.uv, 0.0);
    return vec4f(c.rgb * c.a, c.a);
}
"#;

/// texture+sampler(+uniform) bind-group layout shared by every pass.
pub fn tex_layout(device: &wgpu::Device, with_uniform: bool, label: &str) -> wgpu::BindGroupLayout {
    let mut entries = vec![
        wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: 1,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        },
    ];
    if with_uniform {
        entries.push(wgpu::BindGroupLayoutEntry {
            binding: 2,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        });
    }
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(label),
        entries: &entries,
    })
}

/// The two geometry blend states (D3D SRCALPHA/INVSRCALPHA and SRCALPHA/ONE).
pub fn blend_state(additive: bool) -> wgpu::BlendState {
    let dst = if additive {
        wgpu::BlendFactor::One
    } else {
        wgpu::BlendFactor::OneMinusSrcAlpha
    };
    let comp = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::SrcAlpha,
        dst_factor: dst,
        operation: wgpu::BlendOperation::Add,
    };
    wgpu::BlendState {
        color: comp,
        alpha: comp,
    }
}

/// Premultiplied-alpha over (the overlay pass).
pub fn blend_premultiplied() -> wgpu::BlendState {
    let comp = wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    };
    wgpu::BlendState {
        color: comp,
        alpha: comp,
    }
}

#[derive(Debug)]
pub struct PipelineArgs<'a> {
    pub label: &'a str,
    pub shader: &'a wgpu::ShaderModule,
    pub fs_entry: &'a str,
    pub layouts: &'a [Option<&'a wgpu::BindGroupLayout>],
    pub vertex_layouts: &'a [wgpu::VertexBufferLayout<'a>],
    pub topology: wgpu::PrimitiveTopology,
    pub format: wgpu::TextureFormat,
    pub blend: Option<wgpu::BlendState>,
}

pub fn make_pipeline(device: &wgpu::Device, a: &PipelineArgs<'_>) -> wgpu::RenderPipeline {
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(a.label),
        bind_group_layouts: a.layouts,
        immediate_size: 0,
    });
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(a.label),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: a.shader,
            entry_point: Some("vs_main"),
            buffers: a.vertex_layouts,
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: a.shader,
            entry_point: Some(a.fs_entry),
            targets: &[Some(wgpu::ColorTargetState {
                format: a.format,
                blend: a.blend,
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: Default::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: a.topology,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}
