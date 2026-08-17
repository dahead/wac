//! The wgpu backend: renders the engine's [`FramePlan`] + draw lists on the
//! GPU and presents to the host window. Pass order per frame mirrors
//! [`MilkEngine::execute_cpu`]: motion vectors onto the feedback source →
//! warp/decay resample into the other canvas → shapes/waves/borders on top
//! (with snapshot copies for textured shapes) → composite to the surface
//! (plus the picker overlay). The canvases ping-pong for the feedback loop.
//!
//! Init is fallible; the plugin falls back to the CPU/softbuffer backend when
//! no adapter/surface is available (or `WAC_MILK_NOGPU=1`).

pub mod geom;
pub mod md2;
pub mod md2_wgsl;
#[cfg(target_os = "macos")]
mod metal_layer;
pub mod noise;
pub mod pipe;
pub mod textures;

use raw_window_handle::{RawDisplayHandle, RawWindowHandle};
use wgpu::util::DeviceExt;

use crate::draw::{Blend, DrawList};
use crate::engine::FramePlan;
use crate::warp::{MESH_X, MESH_Y};
use geom::{Converted, GVERT_LAYOUT, Step, Topology};

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct WarpVert {
    pos: [f32; 2],
    uv: [f32; 2],
    /// Blend-pattern alpha (1 outside a dual-shader soft cut). The fixed
    /// warp shader ignores it; the MD2 wrappers pass it to the fragment.
    alpha: f32,
}

pub(crate) const WARP_VERT_LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: std::mem::size_of::<WarpVert>() as wgpu::BufferAddress,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32],
};

/// The MD2 comp pass's vertex: position + blend alpha (uv derives from pos).
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct CompVert {
    pos: [f32; 2],
    alpha: f32,
}

pub(crate) const COMP_VERT_LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
    array_stride: std::mem::size_of::<CompVert>() as wgpu::BufferAddress,
    step_mode: wgpu::VertexStepMode::Vertex,
    attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32],
};

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct WarpUniform {
    decay: f32,
    half_u: f32,
    half_v: f32,
    _pad: f32,
}

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
struct CompUniform {
    shade: [[f32; 4]; 4],
    echo_alpha: f32,
    echo_zoom: f32,
    echo_orient: f32,
    gamma: f32,
    flags: u32,
    dim: f32,
    _p0: f32,
    _p1: f32,
}

struct Canvas {
    tex: wgpu::Texture,
    view: wgpu::TextureView,
}

fn make_canvas(device: &wgpu::Device, w: u32, h: u32, label: &str) -> Canvas {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: w.max(1),
            height: h.max(1),
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: pipe::CANVAS_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC
            | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
    Canvas { tex, view }
}

pub struct GpuRenderer {
    device: wgpu::Device,
    queue: wgpu::Queue,
    /// `None` in offscreen (headless verification) mode.
    surface: Option<wgpu::Surface<'static>>,
    /// The layer `surface` presents into on macOS. Owned here so it outlives
    /// the surface; see [`metal_layer`] for why the plugin builds its own.
    #[cfg(target_os = "macos")]
    metal_layer: Option<metal_layer::MetalLayer>,
    /// The render target in offscreen mode.
    offscreen: Option<Canvas>,
    config: wgpu::SurfaceConfiguration,
    // Feedback ping-pong + the snapshot source for textured shapes.
    canvas: [Canvas; 2],
    snap: Canvas,
    /// Index of the feedback *source* (the CPU path's `prev`).
    cur: usize,
    sampler_clamp: wgpu::Sampler,
    sampler_repeat: wgpu::Sampler,
    // Warp pass.
    warp_pipe: wgpu::RenderPipeline,
    warp_bgl: wgpu::BindGroupLayout,
    warp_vbuf: wgpu::Buffer,
    /// The warp mesh again with blend-pattern alphas (dual-shader soft cuts).
    warp_vbuf_blend: wgpu::Buffer,
    warp_ibuf: wgpu::Buffer,
    warp_index_count: u32,
    warp_ubuf: wgpu::Buffer,
    /// MD2 comp geometry: a static fullscreen quad (alpha 1), and the
    /// per-vertex-alpha grid used for the incoming preset while blending.
    comp_vbuf_full: wgpu::Buffer,
    comp_vbuf_blend: wgpu::Buffer,
    // Geometry pipelines: [tri, tri_tex, line] × [alpha, additive].
    tri_pipes: [wgpu::RenderPipeline; 2],
    tri_tex_pipes: [wgpu::RenderPipeline; 2],
    line_pipes: [wgpu::RenderPipeline; 2],
    tex_bgl: wgpu::BindGroupLayout,
    // Composite + overlay (surface-format passes).
    comp_pipe: wgpu::RenderPipeline,
    comp_bgl: wgpu::BindGroupLayout,
    comp_ubuf: wgpu::Buffer,
    overlay_pipe: wgpu::RenderPipeline,
    overlay_tex: Option<Canvas>,
    /// MilkDrop 2 shader resources (noise, blur pyramid, pipeline cache).
    md2: md2::Md2Gpu,
}

impl std::fmt::Debug for GpuRenderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GpuRenderer")
            .field("w", &self.config.width)
            .field("h", &self.config.height)
            .finish_non_exhaustive()
    }
}

impl GpuRenderer {
    pub fn new(
        window: RawWindowHandle,
        // Unused on macOS: the surface is built from a layer, not a handle pair.
        #[cfg_attr(target_os = "macos", allow(unused_variables))] display: RawDisplayHandle,
        w: u32,
        h: u32,
    ) -> Result<Self, String> {
        #[allow(unused_mut)]
        let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
        #[cfg(target_os = "windows")]
        {
            // Same rationale as the host renderer: wgpu's Vulkan swapchain
            // stalls on Windows; DX12 doesn't.
            desc.backends = wgpu::Backends::DX12;
        }
        let instance = wgpu::Instance::new(desc.with_env());

        // macOS: build the CAMetalLayer ourselves and hand wgpu the layer
        // rather than the window handle. Going through the handle would pull
        // in `raw-window-metal`, whose ObjC class the host has already
        // registered — see the `metal_layer` module.
        #[cfg(target_os = "macos")]
        let (surface, metal_layer) = {
            let RawWindowHandle::AppKit(handle) = window else {
                return Err("expected an AppKit window handle".into());
            };
            // SAFETY: the host guarantees the window outlives the plugin and
            // calls `quit` (dropping this renderer) before destroying it.
            let layer = unsafe { metal_layer::MetalLayer::from_ns_view(handle.ns_view) }?;
            // SAFETY: the layer is a valid `CAMetalLayer` and is kept alive by
            // the `MetalLayer` stored alongside the surface below.
            let surface = unsafe {
                instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::CoreAnimationLayer(
                    layer.as_ptr(),
                ))
            }
            .map_err(|e| format!("surface: {e}"))?;
            (surface, Some(layer))
        };

        #[cfg(not(target_os = "macos"))]
        // SAFETY: the host guarantees the window/display outlive the plugin
        // and calls `quit` (dropping this renderer) before destroying them.
        let surface = unsafe {
            instance.create_surface_unsafe(wgpu::SurfaceTargetUnsafe::RawHandle {
                raw_display_handle: Some(display),
                raw_window_handle: window,
            })
        }
        .map_err(|e| format!("surface: {e}"))?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            force_fallback_adapter: false,
            compatible_surface: Some(&surface),
        }))
        .map_err(|e| format!("adapter: {e}"))?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("milkdrop device"),
            ..Default::default()
        }))
        .map_err(|e| format!("device: {e}"))?;

        let caps = surface.get_capabilities(&adapter);
        // Prefer a non-sRGB surface: the canvas holds raw MilkDrop bytes and
        // the CPU/softbuffer path presents them unencoded.
        let format = [
            wgpu::TextureFormat::Bgra8Unorm,
            wgpu::TextureFormat::Rgba8Unorm,
        ]
        .into_iter()
        .find(|f| caps.formats.contains(f))
        .unwrap_or(caps.formats[0]);
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: w.max(1),
            height: h.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            desired_maximum_frame_latency: 2,
            alpha_mode: caps.alpha_modes[0],
            view_formats: vec![],
        };
        surface.configure(&device, &config);
        #[allow(unused_mut)]
        let mut this = Self::build(device, queue, Some(surface), config);
        #[cfg(target_os = "macos")]
        {
            this.metal_layer = metal_layer;
        }
        Ok(this)
    }

    /// Headless renderer: no window/surface — frames render into an
    /// offscreen canvas readable via [`read_offscreen`](Self::read_offscreen)
    /// (the vis equivalent of the app's `--shot` tools).
    pub fn new_offscreen(w: u32, h: u32) -> Result<Self, String> {
        let desc = wgpu::InstanceDescriptor::new_without_display_handle();
        let instance = wgpu::Instance::new(desc.with_env());
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            force_fallback_adapter: false,
            compatible_surface: None,
        }))
        .map_err(|e| format!("adapter: {e}"))?;
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("milkdrop offscreen device"),
            ..Default::default()
        }))
        .map_err(|e| format!("device: {e}"))?;
        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format: pipe::CANVAS_FORMAT,
            width: w.max(1),
            height: h.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            desired_maximum_frame_latency: 2,
            alpha_mode: wgpu::CompositeAlphaMode::Opaque,
            view_formats: vec![],
        };
        Ok(Self::build(device, queue, None, config))
    }

    fn build(
        device: wgpu::Device,
        queue: wgpu::Queue,
        surface: Option<wgpu::Surface<'static>>,
        config: wgpu::SurfaceConfiguration,
    ) -> Self {
        let format = config.format;
        let sampler = |mode: wgpu::AddressMode, label: &str| {
            device.create_sampler(&wgpu::SamplerDescriptor {
                label: Some(label),
                address_mode_u: mode,
                address_mode_v: mode,
                address_mode_w: mode,
                mag_filter: wgpu::FilterMode::Linear,
                min_filter: wgpu::FilterMode::Linear,
                ..Default::default()
            })
        };
        let sampler_clamp = sampler(wgpu::AddressMode::ClampToEdge, "milk clamp");
        let sampler_repeat = sampler(wgpu::AddressMode::Repeat, "milk repeat");

        let shader = |src: &str, label: &str| {
            device.create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(src.into()),
            })
        };
        let warp_shader = shader(pipe::WARP_WGSL, "milk warp");
        let geom_shader = shader(pipe::GEOM_WGSL, "milk geom");
        let comp_shader = shader(pipe::COMP_WGSL, "milk comp");
        let overlay_shader = shader(pipe::OVERLAY_WGSL, "milk overlay");

        let warp_bgl = pipe::tex_layout(&device, true, "milk warp bgl");
        let tex_bgl = pipe::tex_layout(&device, false, "milk tex bgl");
        let comp_bgl = pipe::tex_layout(&device, true, "milk comp bgl");

        let warp_pipe = pipe::make_pipeline(
            &device,
            &pipe::PipelineArgs {
                label: "milk warp",
                shader: &warp_shader,
                fs_entry: "fs_main",
                layouts: &[Some(&warp_bgl)],
                vertex_layouts: &[WARP_VERT_LAYOUT],
                topology: wgpu::PrimitiveTopology::TriangleList,
                format: pipe::CANVAS_FORMAT,
                blend: None,
            },
        );
        let geom_pipe = |fs: &str, topo: wgpu::PrimitiveTopology, add: bool, textured: bool| {
            let layouts: &[Option<&wgpu::BindGroupLayout>] =
                if textured { &[Some(&tex_bgl)] } else { &[] };
            pipe::make_pipeline(
                &device,
                &pipe::PipelineArgs {
                    label: "milk geom",
                    shader: &geom_shader,
                    fs_entry: fs,
                    layouts,
                    vertex_layouts: &[GVERT_LAYOUT],
                    topology: topo,
                    format: pipe::CANVAS_FORMAT,
                    blend: Some(pipe::blend_state(add)),
                },
            )
        };
        use wgpu::PrimitiveTopology::{LineList, TriangleList};
        let tri_pipes = [
            geom_pipe("fs_plain", TriangleList, false, false),
            geom_pipe("fs_plain", TriangleList, true, false),
        ];
        let tri_tex_pipes = [
            geom_pipe("fs_tex", TriangleList, false, true),
            geom_pipe("fs_tex", TriangleList, true, true),
        ];
        let line_pipes = [
            geom_pipe("fs_plain", LineList, false, false),
            geom_pipe("fs_plain", LineList, true, false),
        ];
        let comp_pipe = pipe::make_pipeline(
            &device,
            &pipe::PipelineArgs {
                label: "milk comp",
                shader: &comp_shader,
                fs_entry: "fs_main",
                layouts: &[Some(&comp_bgl)],
                vertex_layouts: &[],
                topology: TriangleList,
                format,
                blend: None,
            },
        );
        let overlay_pipe = pipe::make_pipeline(
            &device,
            &pipe::PipelineArgs {
                label: "milk overlay",
                shader: &overlay_shader,
                fs_entry: "fs_main",
                layouts: &[Some(&tex_bgl)],
                vertex_layouts: &[],
                topology: TriangleList,
                format,
                blend: Some(pipe::blend_premultiplied()),
            },
        );

        // Static warp grid indices; the vertex buffer is rewritten per frame.
        let mut indices: Vec<u32> = Vec::with_capacity(MESH_X * MESH_Y * 6);
        let stride = (MESH_X + 1) as u32;
        for gy in 0..MESH_Y as u32 {
            for gx in 0..MESH_X as u32 {
                let i0 = gy * stride + gx;
                let (i1, i2, i3) = (i0 + 1, i0 + stride, i0 + stride + 1);
                indices.extend([i0, i2, i1, i1, i2, i3]);
            }
        }
        let warp_ibuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("milk warp indices"),
            contents: bytemuck::cast_slice(&indices),
            usage: wgpu::BufferUsages::INDEX,
        });
        let warp_vert_buf = |label: &str| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: (std::mem::size_of::<WarpVert>() * (MESH_X + 1) * (MESH_Y + 1)) as u64,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let warp_vbuf = warp_vert_buf("milk warp verts");
        let warp_vbuf_blend = warp_vert_buf("milk warp verts blend");
        // Fullscreen comp quad: two triangles, alpha 1.
        let quad = [
            [-1f32, -1.0],
            [1.0, -1.0],
            [-1.0, 1.0],
            [1.0, -1.0],
            [1.0, 1.0],
            [-1.0, 1.0],
        ]
        .map(|pos| CompVert { pos, alpha: 1.0 });
        let comp_vbuf_full = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("milk comp quad"),
            contents: bytemuck::cast_slice(&quad),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let comp_vbuf_blend = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("milk comp blend grid"),
            size: (std::mem::size_of::<CompVert>() * (MESH_X + 1) * (MESH_Y + 1)) as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let ubuf = |size: u64, label: &str| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let warp_ubuf = ubuf(std::mem::size_of::<WarpUniform>() as u64, "milk warp u");
        let comp_ubuf = ubuf(std::mem::size_of::<CompUniform>() as u64, "milk comp u");

        let canvas = [
            make_canvas(&device, config.width, config.height, "milk canvas 0"),
            make_canvas(&device, config.width, config.height, "milk canvas 1"),
        ];
        let snap = make_canvas(&device, config.width, config.height, "milk snap");
        let md2 = md2::Md2Gpu::new(&device, &queue, format, config.width, config.height);
        let offscreen = surface
            .is_none()
            .then(|| make_canvas(&device, config.width, config.height, "milk offscreen"));

        Self {
            device,
            queue,
            surface,
            #[cfg(target_os = "macos")]
            metal_layer: None,
            offscreen,
            config,
            canvas,
            snap,
            cur: 0,
            sampler_clamp,
            sampler_repeat,
            warp_pipe,
            warp_bgl,
            warp_vbuf,
            warp_vbuf_blend,
            warp_ibuf,
            warp_index_count: indices.len() as u32,
            warp_ubuf,
            comp_vbuf_full,
            comp_vbuf_blend,
            tri_pipes,
            tri_tex_pipes,
            line_pipes,
            tex_bgl,
            comp_pipe,
            comp_bgl,
            comp_ubuf,
            overlay_pipe,
            overlay_tex: None,
            md2,
        }
    }

    /// Where `sampler_<name>` custom textures load from (first hit wins).
    pub fn set_texture_dirs(&mut self, dirs: Vec<std::path::PathBuf>) {
        self.md2.set_texture_dirs(dirs);
    }

    pub fn resize(&mut self, w: u32, h: u32) {
        self.config.width = w.max(1);
        self.config.height = h.max(1);
        // Our sublayer does not inherit the view's bounds/scale; track them
        // here (what `raw-window-metal`'s observer would do) before wgpu sizes
        // the drawable to match.
        #[cfg(target_os = "macos")]
        if let Some(layer) = &self.metal_layer {
            layer.sync();
        }
        if let Some(surface) = &self.surface {
            surface.configure(&self.device, &self.config);
        }
        if self.offscreen.is_some() {
            self.offscreen = Some(make_canvas(
                &self.device,
                self.config.width,
                self.config.height,
                "milk offscreen",
            ));
        }
        self.canvas = [
            make_canvas(&self.device, w, h, "milk canvas 0"),
            make_canvas(&self.device, w, h, "milk canvas 1"),
        ];
        self.snap = make_canvas(&self.device, w, h, "milk snap");
        self.overlay_tex = None;
        self.md2
            .resize(&self.device, self.config.width, self.config.height);
    }

    /// Run the geometry steps onto `target` (Load), copying `target` into
    /// the snapshot texture at snapshot markers.
    fn geom_passes(
        &self,
        enc: &mut wgpu::CommandEncoder,
        target: &Canvas,
        conv: &Converted,
        vbuf: &wgpu::Buffer,
    ) {
        let mut snap_bind: Option<wgpu::BindGroup> = None;
        let mut idx = 0usize;
        while idx < conv.steps.len() {
            // Handle snapshot markers between passes.
            if let Step::Snapshot = conv.steps[idx] {
                enc.copy_texture_to_texture(
                    target.tex.as_image_copy(),
                    self.snap.tex.as_image_copy(),
                    target.tex.size(),
                );
                snap_bind = None;
                idx += 1;
                continue;
            }
            // Open one pass covering the draw steps until the next snapshot.
            let mut rpass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("milk geom"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            rpass.set_vertex_buffer(0, vbuf.slice(..));
            while idx < conv.steps.len() {
                let Step::Draw {
                    topology,
                    blend,
                    textured,
                    start,
                    count,
                } = conv.steps[idx]
                else {
                    break; // snapshot: close this pass
                };
                let b = (blend == Blend::Additive) as usize;
                let pipeline = match (topology, textured) {
                    (Topology::Tris, false) => &self.tri_pipes[b],
                    (Topology::Tris, true) => &self.tri_tex_pipes[b],
                    (Topology::Lines, _) => &self.line_pipes[b],
                };
                rpass.set_pipeline(pipeline);
                if textured {
                    let bind = snap_bind.get_or_insert_with(|| {
                        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                            label: Some("milk snap bind"),
                            layout: &self.tex_bgl,
                            entries: &[
                                wgpu::BindGroupEntry {
                                    binding: 0,
                                    resource: wgpu::BindingResource::TextureView(&self.snap.view),
                                },
                                wgpu::BindGroupEntry {
                                    binding: 1,
                                    resource: wgpu::BindingResource::Sampler(&self.sampler_clamp),
                                },
                            ],
                        })
                    });
                    rpass.set_bind_group(0, &*bind, &[]);
                }
                rpass.draw(start..start + count, 0..1);
                idx += 1;
            }
        }
    }

    /// Render one planned frame and present it. `overlay` is the picker
    /// scratch (`0x00RRGGBB`, zero = transparent) drawn over the composite.
    pub fn render(
        &mut self,
        plan: &FramePlan,
        pre: &DrawList,
        post: &DrawList,
        overlay: Option<&[u32]>,
    ) {
        let (w, h) = (self.config.width, self.config.height);

        // Per-frame data: warp mesh UVs, warp + composite uniforms.
        let mut wv = Vec::with_capacity((MESH_X + 1) * (MESH_Y + 1));
        for (gy, row) in plan.uvs.iter().enumerate() {
            for (gx, &(u, v)) in row.iter().enumerate() {
                wv.push(WarpVert {
                    pos: [
                        gx as f32 / MESH_X as f32 * 2.0 - 1.0,
                        1.0 - gy as f32 / MESH_Y as f32 * 2.0,
                    ],
                    uv: [u, v],
                    alpha: 1.0,
                });
            }
        }
        self.queue
            .write_buffer(&self.warp_vbuf, 0, bytemuck::cast_slice(&wv));
        // Dual-shader soft cut: the same mesh with the blend-pattern alphas
        // (the incoming preset's passes), plus the comp grid.
        if let Some(alphas) = &plan.blend_alphas {
            let mut cv = Vec::with_capacity(wv.len());
            for (i, v) in wv.iter_mut().enumerate() {
                v.alpha = alphas[i / (MESH_X + 1)][i % (MESH_X + 1)];
                cv.push(CompVert {
                    pos: v.pos,
                    alpha: v.alpha,
                });
            }
            self.queue
                .write_buffer(&self.warp_vbuf_blend, 0, bytemuck::cast_slice(&wv));
            self.queue
                .write_buffer(&self.comp_vbuf_blend, 0, bytemuck::cast_slice(&cv));
        }
        self.queue.write_buffer(
            &self.warp_ubuf,
            0,
            bytemuck::bytes_of(&WarpUniform {
                decay: plan.warp.decay.clamp(0.0, 1.0) as f32,
                half_u: 0.5 / w as f32,
                half_v: 0.5 / h as f32,
                _pad: 0.0,
            }),
        );
        let cp = &plan.comp;
        let flags = (cp.brighten as u32)
            | (cp.darken as u32) << 1
            | (cp.solarize as u32) << 2
            | (cp.invert as u32) << 3;
        self.queue.write_buffer(
            &self.comp_ubuf,
            0,
            bytemuck::bytes_of(&CompUniform {
                shade: shade_corners(cp.shader, cp.time),
                echo_alpha: if cp.echo_alpha > 0.001 {
                    cp.echo_alpha as f32
                } else {
                    0.0
                },
                echo_zoom: if cp.echo_zoom.abs() > 1e-6 {
                    cp.echo_zoom as f32
                } else {
                    1.0
                },
                echo_orient: cp.echo_orient.rem_euclid(4) as f32,
                gamma: cp.gamma.max(0.0) as f32,
                flags,
                dim: 1.0,
                _p0: 0.0,
                _p1: 0.0,
            }),
        );

        use wgpu::CurrentSurfaceTexture as Cst;
        let frame = match &self.surface {
            Some(surface) => match surface.get_current_texture() {
                Cst::Success(t) | Cst::Suboptimal(t) => Some(t),
                Cst::Outdated | Cst::Lost => {
                    // Reconfigure and drop this frame; the next one presents.
                    surface.configure(&self.device, &self.config);
                    return;
                }
                other => {
                    tracing::warn!(?other, "milkdrop gpu: dropped frame");
                    return;
                }
            },
            None => None,
        };
        let sview = match (&frame, &self.offscreen) {
            (Some(f), _) => f
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default()),
            (None, Some(c)) => c.tex.create_view(&wgpu::TextureViewDescriptor::default()),
            (None, None) => return,
        };

        let mkbuf = |conv: &Converted, label: &str| -> Option<wgpu::Buffer> {
            (!conv.verts.is_empty()).then(|| {
                self.device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some(label),
                        contents: bytemuck::cast_slice(&conv.verts),
                        usage: wgpu::BufferUsages::VERTEX,
                    })
            })
        };
        let pre_conv = geom::convert(pre, w as usize, h as usize);
        let post_conv = geom::convert(post, w as usize, h as usize);
        let pre_buf = mkbuf(&pre_conv, "milk pre verts");
        let post_buf = mkbuf(&post_conv, "milk post verts");

        // MilkDrop 2 preset shaders: translate/compile (cached per preset)
        // and fill the per-pass uniforms. Either stage falls back to the
        // fixed MD1 pass when unavailable. During a soft cut the outgoing
        // preset's shaders compile/fill slot 1 (both stay cached).
        let (md2_warp, md2_comp) = match &plan.md2 {
            Some(f) => {
                let (has_warp, has_comp) = self.md2.ensure_pipelines(&self.device, &self.queue, f);
                if has_warp || has_comp {
                    self.md2.write_uniform(
                        &self.queue,
                        f,
                        0,
                        w,
                        h,
                        shade_corners_raw(f.time_global),
                    );
                }
                (has_warp, has_comp)
            }
            None => (false, false),
        };
        let (md2_warp_old, md2_comp_old) = match (&plan.md2_old, plan.blend_alphas.is_some()) {
            (Some(f), true) => {
                let (has_warp, has_comp) = self.md2.ensure_pipelines(&self.device, &self.queue, f);
                if has_warp || has_comp {
                    self.md2.write_uniform(
                        &self.queue,
                        f,
                        1,
                        w,
                        h,
                        shade_corners_raw(f.time_global),
                    );
                }
                (has_warp, has_comp)
            }
            _ => (false, false),
        };

        let (src, dst) = (self.cur, 1 - self.cur);
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("milk frame"),
            });

        // 1. Motion vectors onto the feedback source.
        if let Some(buf) = &pre_buf {
            self.geom_passes(&mut enc, &self.canvas[src], &pre_conv, buf);
        }

        // 2. Warp: sample canvas[src] into canvas[dst] — the MD2 warp
        // shader when the preset has one, else the fixed decay resample.
        // During a dual-shader soft cut the outgoing preset draws the full
        // mesh first (alpha 1), then the incoming one alpha-blends over it
        // with the per-vertex blend-pattern alphas (WarpedBlit_Shaders 0+1).
        if md2_warp {
            let new_id = plan.md2.as_ref().expect("md2_warp").preset.id;
            let dual_warp = md2_warp_old && plan.blend_alphas.is_some();
            let bind = self.md2.bind_group(
                &self.device,
                &self.canvas[src].view,
                &self.sampler_clamp,
                &self.sampler_repeat,
                0,
            );
            let bind_old = dual_warp.then(|| {
                self.md2.bind_group(
                    &self.device,
                    &self.canvas[src].view,
                    &self.sampler_clamp,
                    &self.sampler_repeat,
                    1,
                )
            });
            let mut rpass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("md2 warp"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.canvas[dst].view,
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
            rpass.set_index_buffer(self.warp_ibuf.slice(..), wgpu::IndexFormat::Uint32);
            if let Some(bind_old) = &bind_old {
                let old_id = plan.md2_old.as_ref().expect("dual_warp").preset.id;
                rpass.set_pipeline(self.md2.warp_pipeline(old_id).expect("dual_warp"));
                rpass.set_bind_group(0, bind_old, &[]);
                if let Some(custom) = self.md2.custom_bind(old_id) {
                    rpass.set_bind_group(1, custom, &[]);
                }
                rpass.set_vertex_buffer(0, self.warp_vbuf.slice(..));
                rpass.draw_indexed(0..self.warp_index_count, 0, 0..1);
            }
            rpass.set_pipeline(self.md2.warp_pipeline(new_id).expect("checked above"));
            rpass.set_bind_group(0, &bind, &[]);
            if let Some(custom) = self.md2.custom_bind(new_id) {
                rpass.set_bind_group(1, custom, &[]);
            } else if bind_old.is_some() {
                // wgpu keeps group 1 bound from the old pass otherwise.
                rpass.set_bind_group(1, None::<&wgpu::BindGroup>, &[]);
            }
            rpass.set_vertex_buffer(
                0,
                if dual_warp {
                    self.warp_vbuf_blend.slice(..)
                } else {
                    self.warp_vbuf.slice(..)
                },
            );
            rpass.draw_indexed(0..self.warp_index_count, 0, 0..1);
        } else {
            let warp_bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("milk warp bind"),
                layout: &self.warp_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&self.canvas[src].view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(if plan.warp.wrap {
                            &self.sampler_repeat
                        } else {
                            &self.sampler_clamp
                        }),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.warp_ubuf.as_entire_binding(),
                    },
                ],
            });
            let mut rpass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("milk warp"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.canvas[dst].view,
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
            rpass.set_pipeline(&self.warp_pipe);
            rpass.set_bind_group(0, &warp_bind, &[]);
            rpass.set_vertex_buffer(0, self.warp_vbuf.slice(..));
            rpass.set_index_buffer(self.warp_ibuf.slice(..), wgpu::IndexFormat::Uint32);
            rpass.draw_indexed(0..self.warp_index_count, 0, 0..1);
        }

        // 3. Shapes/waves/borders on the warped frame.
        if let Some(buf) = &post_buf {
            self.geom_passes(&mut enc, &self.canvas[dst], &post_conv, buf);
        }

        // 3b. Blur pyramid (MD2): blur the finished frame for GetBlur1..3.
        // While blending, the outgoing preset's shaders read blur too, so
        // run enough levels for both (packed with the incoming ranges, like
        // the original's single m_pState-driven BlurPasses).
        let blur_levels = plan.md2.as_ref().map_or(0, |f| f.preset.blur_levels).max(
            if md2_warp_old || md2_comp_old {
                plan.md2_old.as_ref().map_or(0, |f| f.preset.blur_levels)
            } else {
                0
            },
        );
        if let Some(f) = &plan.md2
            && (md2_warp || md2_comp || md2_warp_old || md2_comp_old)
            && blur_levels > 0
        {
            self.md2.blur_passes(
                &self.device,
                &self.queue,
                &mut enc,
                &self.canvas[dst].view,
                (w, h),
                &self.sampler_clamp,
                f,
                blur_levels,
            );
        }

        // 4. Composite to the surface (+ overlay): the MD2 comp shader when
        // the preset has one, else the fixed echo/gamma/filters pass.
        {
            let comp_bind = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("milk comp bind"),
                layout: &self.comp_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&self.canvas[dst].view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler_clamp),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: self.comp_ubuf.as_entire_binding(),
                    },
                ],
            });
            let md2_comp_bind = md2_comp.then(|| {
                self.md2.bind_group(
                    &self.device,
                    &self.canvas[dst].view,
                    &self.sampler_clamp,
                    &self.sampler_repeat,
                    0,
                )
            });
            let dual_comp = md2_comp && md2_comp_old && plan.blend_alphas.is_some();
            let md2_comp_bind_old = dual_comp.then(|| {
                self.md2.bind_group(
                    &self.device,
                    &self.canvas[dst].view,
                    &self.sampler_clamp,
                    &self.sampler_repeat,
                    1,
                )
            });
            let overlay_bind = overlay.map(|px| self.upload_overlay(px));
            let mut rpass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("milk comp"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &sview,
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
            if let Some(bind) = &md2_comp_bind {
                let new_id = plan.md2.as_ref().expect("md2_comp").preset.id;
                // Dual-shader soft cut: old comp full-screen first, then the
                // new comp alpha-blended over the per-vertex-alpha grid
                // (ShowToUser_Shaders passes 0+1).
                if let Some(bind_old) = &md2_comp_bind_old {
                    let old_id = plan.md2_old.as_ref().expect("dual_comp").preset.id;
                    rpass.set_pipeline(self.md2.comp_pipeline(old_id).expect("dual_comp"));
                    rpass.set_bind_group(0, bind_old, &[]);
                    if let Some(custom) = self.md2.custom_bind(old_id) {
                        rpass.set_bind_group(1, custom, &[]);
                    }
                    rpass.set_vertex_buffer(0, self.comp_vbuf_full.slice(..));
                    rpass.draw(0..6, 0..1);
                }
                rpass.set_pipeline(self.md2.comp_pipeline(new_id).expect("checked above"));
                rpass.set_bind_group(0, bind, &[]);
                if let Some(custom) = self.md2.custom_bind(new_id) {
                    rpass.set_bind_group(1, custom, &[]);
                } else if md2_comp_bind_old.is_some() {
                    rpass.set_bind_group(1, None::<&wgpu::BindGroup>, &[]);
                }
                if md2_comp_bind_old.is_some() {
                    rpass.set_vertex_buffer(0, self.comp_vbuf_blend.slice(..));
                    rpass.set_index_buffer(self.warp_ibuf.slice(..), wgpu::IndexFormat::Uint32);
                    rpass.draw_indexed(0..self.warp_index_count, 0, 0..1);
                } else {
                    rpass.set_vertex_buffer(0, self.comp_vbuf_full.slice(..));
                    rpass.draw(0..6, 0..1);
                }
            } else {
                rpass.set_pipeline(&self.comp_pipe);
                rpass.set_bind_group(0, &comp_bind, &[]);
                rpass.draw(0..3, 0..1);
            }
            if let Some(bind) = &overlay_bind {
                rpass.set_pipeline(&self.overlay_pipe);
                rpass.set_bind_group(0, bind, &[]);
                rpass.draw(0..3, 0..1);
            }
        }

        self.queue.submit([enc.finish()]);
        if let Some(frame) = frame {
            frame.present();
        }
        self.cur = dst;
    }

    /// Read the offscreen target back as tightly-packed RGBA8 rows
    /// (offscreen mode only).
    pub fn read_offscreen(&self) -> Option<Vec<u8>> {
        let c = self.offscreen.as_ref()?;
        let (w, h) = (self.config.width, self.config.height);
        let unpadded = 4 * w;
        let padded = unpadded.div_ceil(256) * 256;
        let readback = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("milk readback"),
            size: (padded * h) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = self
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("milk readback"),
            });
        enc.copy_texture_to_buffer(
            c.tex.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(h),
                },
            },
            c.tex.size(),
        );
        self.queue.submit([enc.finish()]);
        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device.poll(wgpu::PollType::wait_indefinitely()).ok()?;
        rx.recv().ok()?.ok()?;
        let data = slice.get_mapped_range();
        let mut out = Vec::with_capacity((unpadded * h) as usize);
        for row in 0..h {
            let start = (row * padded) as usize;
            out.extend_from_slice(&data[start..start + unpadded as usize]);
        }
        drop(data);
        readback.unmap();
        Some(out)
    }

    /// Upload the picker scratch (`0x00RRGGBB`, zero = transparent) into the
    /// overlay texture and return its bind group.
    fn upload_overlay(&mut self, px: &[u32]) -> wgpu::BindGroup {
        let (w, h) = (self.config.width, self.config.height);
        if self.overlay_tex.is_none() {
            self.overlay_tex = Some(make_canvas(&self.device, w, h, "milk overlay"));
        }
        let tex = self.overlay_tex.as_ref().unwrap();
        let n = (w as usize) * (h as usize);
        let mut bytes = vec![0u8; n * 4];
        for (i, &p) in px.iter().take(n).enumerate() {
            if p != 0 {
                bytes[i * 4] = (p >> 16) as u8;
                bytes[i * 4 + 1] = (p >> 8) as u8;
                bytes[i * 4 + 2] = p as u8;
                bytes[i * 4 + 3] = 255;
            }
        }
        self.queue.write_texture(
            tex.tex.as_image_copy(),
            &bytes,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * w),
                rows_per_image: Some(h),
            },
            tex.tex.size(),
        );
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("milk overlay bind"),
            layout: &self.tex_bgl,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&tex.view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&self.sampler_clamp),
                },
            ],
        })
    }
}

/// The MD2 comp hue corners — ShowToUser_Shaders' raw shade colors (the
/// preset shader decides how much to apply).
fn shade_corners_raw(time: f32) -> [[f32; 4]; 4] {
    let time = time as f64;
    let mut s = [[1.0f32; 4]; 4];
    for (i, sh) in s.iter_mut().enumerate() {
        let i = i as f64;
        sh[0] = (0.6 + 0.3 * (time * 30.0 * 0.0143 + 3.0 + i * 21.0).sin()) as f32;
        sh[1] = (0.6 + 0.3 * (time * 30.0 * 0.0107 + 1.0 + i * 13.0).sin()) as f32;
        sh[2] = (0.6 + 0.3 * (time * 30.0 * 0.0129 + 6.0 + i * 9.0).sin()) as f32;
        let max = sh[0].max(sh[1]).max(sh[2]);
        for k in sh.iter_mut().take(3) {
            *k /= max;
            *k = 0.5 + 0.5 * *k;
        }
    }
    s
}

/// The fShader corner colors (BL, BR, TL, TR) — the CPU composite's shade
/// block, all-ones when inactive.
fn shade_corners(shader: f64, time: f64) -> [[f32; 4]; 4] {
    let mut s = [[1.0f32; 4]; 4];
    if shader <= 0.001 {
        return s;
    }
    for (i, sh) in s.iter_mut().enumerate() {
        let i = i as f64;
        sh[0] = (0.6 + 0.3 * (time * 30.0 * 0.0143 + 3.0 + i * 21.0).sin()) as f32;
        sh[1] = (0.6 + 0.3 * (time * 30.0 * 0.0107 + 1.0 + i * 13.0).sin()) as f32;
        sh[2] = (0.6 + 0.3 * (time * 30.0 * 0.0129 + 6.0 + i * 9.0).sin()) as f32;
        let max = sh[0].max(sh[1]).max(sh[2]);
        for k in sh.iter_mut().take(3) {
            *k /= max;
            *k = 0.5 + 0.5 * *k;
            *k = *k * shader as f32 + (1.0 - shader as f32);
        }
    }
    s
}
