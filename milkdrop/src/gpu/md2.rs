//! GPU resources and passes for MilkDrop 2 preset shaders: the shared
//! uniform block (`ApplyShaderParams`), the six synthesized noise textures,
//! the blur pyramid (`BlurPasses`), and the pipeline cache for translated
//! warp/comp shaders.

use super::md2_wgsl;
use super::pipe::{self, CANVAS_FORMAT};
use super::textures::TexCache;
use crate::blend::Rng;
use crate::md2::Md2Frame;

#[repr(C)]
#[derive(Debug, Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct Md2Uniform {
    rand_frame: [f32; 4],
    rand_preset: [f32; 4],
    c: [[f32; 4]; 14],
    shade: [[f32; 4]; 4],
    diffuse: [f32; 4],
    q: [[f32; 4]; 8],
    ts_noise: [[f32; 4]; 6],
    rot: [[f32; 16]; 24],
}

struct Tex {
    view: wgpu::TextureView,
    /// texsize uniform value (w, h, 1/w, 1/h).
    ts: [f32; 4],
}

fn make_noise_tex(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    size: u32,
    depth: u32,
    bytes: &[u8],
) -> Tex {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: depth,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: if depth > 1 {
            wgpu::TextureDimension::D3
        } else {
            wgpu::TextureDimension::D2
        },
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        tex.as_image_copy(),
        bytes,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * size),
            rows_per_image: Some(size),
        },
        tex.size(),
    );
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    let s = size as f32;
    Tex {
        view,
        ts: [s, s, 1.0 / s, 1.0 / s],
    }
}

/// A blur render target (created at the original's snapped sizes).
struct BlurTex {
    tex: wgpu::Texture,
    view: wgpu::TextureView,
    w: u32,
    h: u32,
}

pub struct Md2Gpu {
    pub layout: wgpu::BindGroupLayout,
    /// Per-pass uniforms: slot 0 = the current preset, slot 1 = the
    /// outgoing preset during a dual-shader soft cut.
    ubufs: [wgpu::Buffer; 2],
    sampler_pc: wgpu::Sampler,
    sampler_pw: wgpu::Sampler,
    noise: [Tex; 6],
    blur: Vec<BlurTex>,
    blur_pipes: [wgpu::RenderPipeline; 2],
    blur_bgl: wgpu::BindGroupLayout,
    blur_ubufs: [wgpu::Buffer; 6],
    /// Compiled pipelines, most-recent last — two entries so both presets
    /// of a soft cut stay compiled. `None` pipelines mean
    /// translation/compilation failed (MD1 fallback for that stage).
    cache: Vec<PresetPipes>,
    /// Disk-loaded `sampler_<name>` textures (group 1).
    tex_cache: TexCache,
    surface_format: wgpu::TextureFormat,
}

/// One preset's compiled shader state, cached by preset id.
struct PresetPipes {
    id: u64,
    warp: Option<wgpu::RenderPipeline>,
    comp: Option<wgpu::RenderPipeline>,
    /// The group-1 bind (texsize uniform + custom textures), when the
    /// preset's shaders reference any.
    custom: Option<wgpu::BindGroup>,
}

impl std::fmt::Debug for Md2Gpu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Md2Gpu").finish_non_exhaustive()
    }
}

const BLUR_WGSL: &str = r#"
struct BlurUniform {
    srctexsize: vec4f,
    wv: vec4f,
    dv: vec4f,
    sbw: vec4f,   // fscale, fbias, w_div, 0
    edge: vec4f,  // w_div, edge1, edge2, edge3 (vertical pass)
};
@group(0) @binding(0) var t: texture_2d<f32>;
@group(0) @binding(1) var s: sampler;
@group(0) @binding(2) var<uniform> u: BlurUniform;

struct VOut { @builtin(position) pos: vec4f, @location(0) uv: vec2f };

@vertex
fn vs_main(@builtin(vertex_index) i: u32) -> VOut {
    let xy = vec2f(f32((i << 1u) & 2u), f32(i & 2u));
    var o: VOut;
    o.pos = vec4f(xy * 2.0 - 1.0, 0.0, 1.0);
    o.uv = vec2f(xy.x, 1.0 - xy.y);
    return o;
}

@fragment
fn fs_blur1(in: VOut) -> @location(0) vec4f {
    // Long horizontal pass.
    let uv2 = in.uv + u.srctexsize.zw;
    var blur = (textureSampleLevel(t, s, uv2 + vec2f(u.dv.x * u.srctexsize.z, 0.0), 0.0).xyz
              + textureSampleLevel(t, s, uv2 - vec2f(u.dv.x * u.srctexsize.z, 0.0), 0.0).xyz) * u.wv.x
             + (textureSampleLevel(t, s, uv2 + vec2f(u.dv.y * u.srctexsize.z, 0.0), 0.0).xyz
              + textureSampleLevel(t, s, uv2 - vec2f(u.dv.y * u.srctexsize.z, 0.0), 0.0).xyz) * u.wv.y
             + (textureSampleLevel(t, s, uv2 + vec2f(u.dv.z * u.srctexsize.z, 0.0), 0.0).xyz
              + textureSampleLevel(t, s, uv2 - vec2f(u.dv.z * u.srctexsize.z, 0.0), 0.0).xyz) * u.wv.z
             + (textureSampleLevel(t, s, uv2 + vec2f(u.dv.w * u.srctexsize.z, 0.0), 0.0).xyz
              + textureSampleLevel(t, s, uv2 - vec2f(u.dv.w * u.srctexsize.z, 0.0), 0.0).xyz) * u.wv.w;
    blur = blur * u.sbw.z;
    blur = blur * u.sbw.x + vec3f(u.sbw.y);
    return vec4f(blur, 1.0);
}

@fragment
fn fs_blur2(in: VOut) -> @location(0) vec4f {
    // Short vertical pass + edge darkening.
    let uv2 = in.uv + vec2f(u.srctexsize.z, 0.0);
    var blur = (textureSampleLevel(t, s, uv2 + vec2f(0.0, u.dv.x * u.srctexsize.w), 0.0).xyz
              + textureSampleLevel(t, s, uv2 - vec2f(0.0, u.dv.x * u.srctexsize.w), 0.0).xyz) * u.wv.x
             + (textureSampleLevel(t, s, uv2 + vec2f(0.0, u.dv.y * u.srctexsize.w), 0.0).xyz
              + textureSampleLevel(t, s, uv2 - vec2f(0.0, u.dv.y * u.srctexsize.w), 0.0).xyz) * u.wv.y;
    blur = blur * u.edge.x;
    var tt = min(min(in.uv.x, in.uv.y), 1.0 - max(in.uv.x, in.uv.y));
    tt = sqrt(max(tt, 0.0));
    tt = u.edge.y + u.edge.z * clamp(tt * u.edge.w, 0.0, 1.0);
    blur = blur * tt;
    return vec4f(blur, 1.0);
}
"#;

impl Md2Gpu {
    pub fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        surface_format: wgpu::TextureFormat,
        canvas_w: u32,
        canvas_h: u32,
    ) -> Self {
        // Noise textures (AddNoiseTex/AddNoiseVol parameters).
        let mut rng = Rng(0x6a09_e667_f3bc_c909);
        let n2 = |rng: &mut Rng, label, size: u32, zoom: usize| {
            let bytes = super::noise::noise_2d(rng, size as usize, zoom);
            make_noise_tex(device, queue, label, size, 1, &bytes)
        };
        let n3 = |rng: &mut Rng, label, size: u32, zoom: usize| {
            let bytes = super::noise::noise_3d(rng, size as usize, zoom);
            make_noise_tex(device, queue, label, size, size, &bytes)
        };
        let noise = [
            n2(&mut rng, "noise_lq", 256, 1),
            n2(&mut rng, "noise_lq_lite", 32, 1),
            n2(&mut rng, "noise_mq", 256, 4),
            n2(&mut rng, "noise_hq", 256, 8),
            n3(&mut rng, "noisevol_lq", 32, 1),
            n3(&mut rng, "noisevol_hq", 32, 4),
        ];

        let point = |mode: wgpu::AddressMode, label: &str| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some(label),
                address_mode_u: mode,
                address_mode_v: mode,
                address_mode_w: mode,
                mag_filter: wgpu::FilterMode::Nearest,
                min_filter: wgpu::FilterMode::Nearest,
                ..Default::default()
            })
        };
        let sampler_pc = point(wgpu::AddressMode::ClampToEdge, "md2 pc");
        let sampler_pw = point(wgpu::AddressMode::Repeat, "md2 pw");

        // The preset-shader bind group layout (matches md2_wgsl::HEADER).
        let tex2 = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        };
        let tex3 = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D3,
                multisampled: false,
            },
            count: None,
        };
        let samp = |binding| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("md2 layout"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                tex2(1),
                samp(2),
                samp(3),
                samp(4),
                samp(5),
                tex2(6),
                tex2(7),
                tex2(8),
                tex2(9),
                tex3(10),
                tex3(11),
                tex2(12),
                tex2(13),
                tex2(14),
            ],
        });
        let ubufs = std::array::from_fn(|i| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(&format!("md2 uniform {i}")),
                size: std::mem::size_of::<Md2Uniform>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });

        // Blur pyramid.
        let blur_bgl = pipe::tex_layout(device, true, "md2 blur bgl");
        let blur_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("md2 blur"),
            source: wgpu::ShaderSource::Wgsl(BLUR_WGSL.into()),
        });
        let blur_pipe = |fs: &str| {
            pipe::make_pipeline(
                device,
                &pipe::PipelineArgs {
                    label: "md2 blur",
                    shader: &blur_shader,
                    fs_entry: fs,
                    layouts: &[Some(&blur_bgl)],
                    vertex_layouts: &[],
                    topology: wgpu::PrimitiveTopology::TriangleList,
                    format: CANVAS_FORMAT,
                    blend: None,
                },
            )
        };
        let blur_pipes = [blur_pipe("fs_blur1"), blur_pipe("fs_blur2")];
        let blur_ubufs = std::array::from_fn(|i| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(&format!("md2 blur u{i}")),
                size: 80, // 5 × vec4f
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        });

        let mut this = Self {
            layout,
            ubufs,
            sampler_pc,
            sampler_pw,
            noise,
            blur: Vec::new(),
            blur_pipes,
            blur_bgl,
            blur_ubufs,
            cache: Vec::new(),
            tex_cache: TexCache::new(),
            surface_format,
        };
        this.resize(device, canvas_w, canvas_h);
        this
    }

    /// (Re)create the blur pyramid at the original's snapped sizes: halve
    /// on passes 0, 1, then every even pass; snap to /16 (w) and /4 (h).
    pub fn resize(&mut self, device: &wgpu::Device, canvas_w: u32, canvas_h: u32) {
        let (mut w, mut h) = (canvas_w.max(1), canvas_h.max(1));
        self.blur.clear();
        for i in 0..6u32 {
            if (i & 1) == 0 || i < 2 {
                w = (w / 2).max(16);
                h = (h / 2).max(16);
            }
            // The original's snap: ((w+3)/16)*16 and ((h+3)/4)*4.
            #[allow(clippy::manual_div_ceil)]
            let w2 = ((w + 3) / 16) * 16;
            #[allow(clippy::manual_div_ceil)]
            let h2 = ((h + 3) / 4) * 4;
            let tex = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("md2 blur tex"),
                size: wgpu::Extent3d {
                    width: w2.max(4),
                    height: h2.max(4),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: CANVAS_FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            });
            let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
            self.blur.push(BlurTex {
                tex,
                view,
                w: w2.max(4),
                h: h2.max(4),
            });
        }
    }

    /// The blur textures the preset shaders read (blur1/2/3 = passes 1/3/5).
    fn blur_views(&self) -> [&wgpu::TextureView; 3] {
        [&self.blur[1].view, &self.blur[3].view, &self.blur[5].view]
    }

    /// Set the custom-texture search dirs (from the plugin's preset dir).
    pub fn set_texture_dirs(&mut self, dirs: Vec<std::path::PathBuf>) {
        self.tex_cache.set_dirs(dirs);
    }

    /// Translate + compile this preset's shaders (and load any custom
    /// textures they reference), caching by preset id. Returns
    /// (warp available, comp available).
    pub fn ensure_pipelines(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        frame: &Md2Frame,
    ) -> (bool, bool) {
        if let Some(p) = self.cache.iter().find(|p| p.id == frame.preset.id) {
            return (p.warp.is_some(), p.comp.is_some());
        }
        // Translate both stages first — they share the custom-texture table
        // (group-1 binding indices must agree across warp and comp).
        let mut texs = Vec::new();
        let translate = |text: &str, warp: bool, texs: &mut Vec<crate::hlsl::TexRef>| {
            if text.trim().is_empty() {
                return None;
            }
            match crate::hlsl::translate_collect(text, texs) {
                Ok(b) => Some(b),
                Err(e) => {
                    tracing::warn!(
                        "milkdrop md2: {} shader translation failed ({e}); using MD1 path",
                        if warp { "warp" } else { "comp" }
                    );
                    None
                }
            }
        };
        let warp_body = translate(&frame.preset.warp_text, true, &mut texs);
        let comp_body = translate(&frame.preset.comp_text, false, &mut texs);

        // Load the referenced textures and build the group-1 bind.
        let custom = (!texs.is_empty()).then(|| {
            let loaded: Vec<_> = texs
                .iter()
                .map(|t| self.tex_cache.get(device, queue, t, frame.preset.id))
                .collect();
            let mut ts = [[0f32; 4]; crate::hlsl::MAX_CUSTOM_TEXS];
            for (i, l) in loaded.iter().enumerate() {
                ts[i] = l.ts;
            }
            let ubuf = device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("md2 custom texsizes"),
                size: std::mem::size_of_val(&ts) as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            queue.write_buffer(&ubuf, 0, bytemuck::cast_slice(&ts));
            let mut entries = vec![wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }];
            for i in 0..loaded.len() as u32 {
                entries.push(wgpu::BindGroupLayoutEntry {
                    binding: i + 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                });
            }
            let bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("md2 custom layout"),
                entries: &entries,
            });
            let mut bind_entries = vec![wgpu::BindGroupEntry {
                binding: 0,
                resource: ubuf.as_entire_binding(),
            }];
            for (i, l) in loaded.iter().enumerate() {
                bind_entries.push(wgpu::BindGroupEntry {
                    binding: i as u32 + 1,
                    resource: wgpu::BindingResource::TextureView(&l.view),
                });
            }
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("md2 custom bind"),
                layout: &bgl,
                entries: &bind_entries,
            });
            (bgl, bind)
        });

        let n_custom = texs.len();
        let build =
            |this: &Self, body: Option<String>, warp: bool| -> Option<wgpu::RenderPipeline> {
                let body = body?;
                let src = md2_wgsl::assemble(warp, &body, n_custom);
                let scope = device.push_error_scope(wgpu::ErrorFilter::Validation);
                let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some(if warp { "md2 warp" } else { "md2 comp" }),
                    source: wgpu::ShaderSource::Wgsl(src.clone().into()),
                });
                let layouts: &[Option<&wgpu::BindGroupLayout>] = match &custom {
                    Some((bgl, _)) => &[Some(&this.layout), Some(bgl)],
                    None => &[Some(&this.layout)],
                };
                let pipeline = pipe::make_pipeline(
                    device,
                    &pipe::PipelineArgs {
                        label: "md2 preset",
                        shader: &module,
                        fs_entry: "fs_main",
                        layouts,
                        vertex_layouts: if warp {
                            &[super::WARP_VERT_LAYOUT]
                        } else {
                            &[super::COMP_VERT_LAYOUT]
                        },
                        topology: wgpu::PrimitiveTopology::TriangleList,
                        format: if warp {
                            CANVAS_FORMAT
                        } else {
                            this.surface_format
                        },
                        // D3DBLEND_SRCALPHA/INVSRCALPHA, like the original's
                        // blend passes; non-blend passes write alpha 1
                        // (pure src).
                        blend: Some(pipe::blend_state(false)),
                    },
                );
                if let Some(err) = pollster::block_on(scope.pop()) {
                    tracing::warn!(
                        "milkdrop md2: {} shader failed to compile ({err}); using MD1 path",
                        if warp { "warp" } else { "comp" }
                    );
                    return None;
                }
                Some(pipeline)
            };
        let warp = build(self, warp_body, true);
        let comp = build(self, comp_body, false);
        let ret = (warp.is_some(), comp.is_some());
        self.cache.push(PresetPipes {
            id: frame.preset.id,
            warp,
            comp,
            custom: custom.map(|(_, bind)| bind),
        });
        if self.cache.len() > 2 {
            self.cache.remove(0);
        }
        ret
    }

    fn pipes(&self, id: u64) -> Option<&PresetPipes> {
        self.cache.iter().find(|p| p.id == id)
    }

    pub fn warp_pipeline(&self, id: u64) -> Option<&wgpu::RenderPipeline> {
        self.pipes(id).and_then(|p| p.warp.as_ref())
    }

    pub fn comp_pipeline(&self, id: u64) -> Option<&wgpu::RenderPipeline> {
        self.pipes(id).and_then(|p| p.comp.as_ref())
    }

    /// The group-1 bind (custom textures), when the preset uses any.
    pub fn custom_bind(&self, id: u64) -> Option<&wgpu::BindGroup> {
        self.pipes(id).and_then(|p| p.custom.as_ref())
    }

    /// Fill one pass's uniform (`ApplyShaderParams`'s constant writes) —
    /// slot 0 = current preset, slot 1 = the blend's outgoing preset.
    pub fn write_uniform(
        &self,
        queue: &wgpu::Queue,
        frame: &Md2Frame,
        slot: usize,
        canvas_w: u32,
        canvas_h: u32,
        shade: [[f32; 4]; 4],
    ) {
        let t = frame.time_global;
        let (aspx, aspy) = if canvas_w > canvas_h {
            (1.0, canvas_h as f32 / canvas_w as f32)
        } else {
            (canvas_w as f32 / canvas_h as f32, 1.0)
        };
        let mip_x = (canvas_w as f32).log2();
        let mip_y = (canvas_w as f32).log2(); // [sic] — the original uses width twice
        let (bmin, bmax) = (frame.blur_min, frame.blur_max);
        let imm = frame.imm_rel;
        let avg = frame.avg_rel;
        let mut c = [[0f32; 4]; 14];
        c[0] = [aspx, aspy, 1.0 / aspx, 1.0 / aspy];
        c[2] = [frame.time_wrapped, frame.fps, frame.frame, frame.progress];
        // note: the original's "vol" is a comma-operator bug that yields
        // treb/3 — kept verbatim, presets were tuned against it.
        c[3] = [imm[0], imm[1], imm[2], 0.3333 * imm[2]];
        c[4] = [avg[0], avg[1], avg[2], 0.3333 * avg[2]];
        c[5] = [bmax[0] - bmin[0], bmin[0], bmax[1] - bmin[1], bmin[1]];
        c[6] = [bmax[2] - bmin[2], bmin[2], bmin[0], bmax[0]];
        c[7] = [
            canvas_w as f32,
            canvas_h as f32,
            1.0 / canvas_w as f32,
            1.0 / canvas_h as f32,
        ];
        c[8] = [
            0.5 + 0.5 * (t * 0.329 + 1.2).cos(),
            0.5 + 0.5 * (t * 1.293 + 3.9).cos(),
            0.5 + 0.5 * (t * 5.070 + 2.5).cos(),
            0.5 + 0.5 * (t * 20.051 + 5.4).cos(),
        ];
        c[9] = [
            0.5 + 0.5 * (t * 0.329 + 1.2).sin(),
            0.5 + 0.5 * (t * 1.293 + 3.9).sin(),
            0.5 + 0.5 * (t * 5.070 + 2.5).sin(),
            0.5 + 0.5 * (t * 20.051 + 5.4).sin(),
        ];
        c[10] = [
            0.5 + 0.5 * (t * 0.0050 + 2.7).cos(),
            0.5 + 0.5 * (t * 0.0085 + 5.3).cos(),
            0.5 + 0.5 * (t * 0.0133 + 4.5).cos(),
            0.5 + 0.5 * (t * 0.0217 + 3.8).cos(),
        ];
        c[11] = [
            0.5 + 0.5 * (t * 0.0050 + 2.7).sin(),
            0.5 + 0.5 * (t * 0.0085 + 5.3).sin(),
            0.5 + 0.5 * (t * 0.0133 + 4.5).sin(),
            0.5 + 0.5 * (t * 0.0217 + 3.8).sin(),
        ];
        c[12] = [mip_x, mip_y, 0.5 * (mip_x + mip_y), 0.0];
        c[13] = [bmin[1], bmax[1], bmin[2], bmax[2]];

        let mut q = [[0f32; 4]; 8];
        for (i, chunk) in frame.q.chunks_exact(4).enumerate() {
            q[i] = [chunk[0], chunk[1], chunk[2], chunk[3]];
        }
        let u = Md2Uniform {
            rand_frame: frame.rand_frame,
            rand_preset: frame.preset.rand_preset,
            c,
            shade,
            diffuse: [1.0, 1.0, 1.0, 1.0],
            q,
            ts_noise: std::array::from_fn(|i| self.noise[i].ts),
            rot: *frame.rot,
        };
        queue.write_buffer(&self.ubufs[slot], 0, bytemuck::bytes_of(&u));
    }

    /// The preset-shader bind group for this frame (`main` = the texture the
    /// stage samples: the feedback source for warp, the finished frame for
    /// comp).
    #[allow(clippy::too_many_arguments)]
    pub fn bind_group(
        &self,
        device: &wgpu::Device,
        main: &wgpu::TextureView,
        s_fc: &wgpu::Sampler,
        s_fw: &wgpu::Sampler,
        slot: usize,
    ) -> wgpu::BindGroup {
        let e = |binding, resource| wgpu::BindGroupEntry { binding, resource };
        let tv = wgpu::BindingResource::TextureView;
        let blur = self.blur_views();
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("md2 bind"),
            layout: &self.layout,
            entries: &[
                e(0, self.ubufs[slot].as_entire_binding()),
                e(1, tv(main)),
                e(2, wgpu::BindingResource::Sampler(s_fc)),
                e(3, wgpu::BindingResource::Sampler(&self.sampler_pc)),
                e(4, wgpu::BindingResource::Sampler(s_fw)),
                e(5, wgpu::BindingResource::Sampler(&self.sampler_pw)),
                e(6, tv(&self.noise[0].view)),
                e(7, tv(&self.noise[1].view)),
                e(8, tv(&self.noise[2].view)),
                e(9, tv(&self.noise[3].view)),
                e(10, tv(&self.noise[4].view)),
                e(11, tv(&self.noise[5].view)),
                e(12, tv(blur[0])),
                e(13, tv(blur[1])),
                e(14, tv(blur[2])),
            ],
        })
    }

    /// Run the blur pyramid (`BlurPasses`): alternating long-horizontal /
    /// short-vertical passes, halving resolution, with the progressive
    /// scale/bias packing the ranges into full precision.
    #[allow(clippy::too_many_arguments)]
    pub fn blur_passes(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        enc: &mut wgpu::CommandEncoder,
        src: &wgpu::TextureView,
        src_size: (u32, u32),
        sampler: &wgpu::Sampler,
        frame: &Md2Frame,
        levels_used: u32,
    ) {
        let passes = (levels_used * 2).min(6) as usize;
        if passes == 0 {
            return;
        }
        const W: [f32; 8] = [4.0, 3.8, 3.5, 2.9, 1.9, 1.2, 0.7, 0.3];
        let (bmin, bmax) = (frame.blur_min, frame.blur_max);
        // Progressive scale/bias from one [min..max] range to the next.
        let mut fscale = [0f32; 3];
        let mut fbias = [0f32; 3];
        fscale[0] = 1.0 / (bmax[0] - bmin[0]);
        fbias[0] = -bmin[0] * fscale[0];
        let tmin = (bmin[1] - bmin[0]) / (bmax[0] - bmin[0]);
        let tmax = (bmax[1] - bmin[0]) / (bmax[0] - bmin[0]);
        fscale[1] = 1.0 / (tmax - tmin);
        fbias[1] = -tmin * fscale[1];
        let tmin = (bmin[2] - bmin[1]) / (bmax[1] - bmin[1]);
        let tmax = (bmax[2] - bmin[1]) / (bmax[1] - bmin[1]);
        fscale[2] = 1.0 / (tmax - tmin);
        fbias[2] = -tmin * fscale[2];

        for i in 0..passes {
            let (srcw, srch) = if i == 0 {
                src_size
            } else {
                (self.blur[i - 1].w, self.blur[i - 1].h)
            };
            let sts = [
                srcw as f32,
                srch as f32,
                1.0 / srcw as f32,
                1.0 / srch as f32,
            ];
            let mut u = [[0f32; 4]; 5];
            u[0] = sts;
            if i % 2 == 0 {
                let w1 = W[0] + W[1];
                let w2 = W[2] + W[3];
                let w3 = W[4] + W[5];
                let w4 = W[6] + W[7];
                u[1] = [w1, w2, w3, w4];
                u[2] = [
                    2.0 * W[1] / w1,
                    2.0 + 2.0 * W[3] / w2,
                    4.0 + 2.0 * W[5] / w3,
                    6.0 + 2.0 * W[7] / w4,
                ];
                u[3] = [fscale[i / 2], fbias[i / 2], 0.5 / (w1 + w2 + w3 + w4), 0.0];
            } else {
                let w1 = W[0] + W[1] + W[2] + W[3];
                let w2 = W[4] + W[5] + W[6] + W[7];
                u[1] = [w1, w2, 0.0, 0.0];
                u[2] = [
                    2.0 * ((W[2] + W[3]) / w1),
                    2.0 + 2.0 * ((W[6] + W[7]) / w2),
                    0.0,
                    0.0,
                ];
                let w_div = 1.0 / ((w1 + w2) * 2.0);
                // Edge darkening only on the first vertical pass.
                let ed = frame.edge_darken;
                u[4] = if i == 1 {
                    [w_div, 1.0 - ed, ed, 5.0]
                } else {
                    [w_div, 1.0, 0.0, 5.0]
                };
            }
            queue.write_buffer(&self.blur_ubufs[i], 0, bytemuck::cast_slice(&u));

            let source = if i == 0 { src } else { &self.blur[i - 1].view };
            let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("md2 blur bind"),
                layout: &self.blur_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(source),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.blur_ubufs[i].as_entire_binding(),
                    },
                ],
            });
            let mut rpass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("md2 blur"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.blur[i].view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rpass.set_pipeline(&self.blur_pipes[i % 2]);
            rpass.set_bind_group(0, &bind, &[]);
            rpass.draw(0..3, 0..1);
        }
        let _ = &self.blur[0].tex; // keep field used
    }
}
