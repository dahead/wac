use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};

use crate::batch::Vertex;

pub(crate) const SHADER: &str = include_str!("shader.wgsl");

/// The format-dependent render pipelines (plain sprites + region-masked). Built once
/// per surface format and shared across every window using that format.
#[derive(Clone)]
pub(crate) struct Pipelines {
    pub(crate) sprite: Arc<wgpu::RenderPipeline>,
    pub(crate) mask: Arc<wgpu::RenderPipeline>,
}

/// Process-wide GPU context shared by every window. Creating a wgpu adapter +
/// device is expensive (≈1 s each on DX12), so all windows share one instead of
/// paying that cost per window — the dominant startup cost on Windows. The
/// instance, adapter, device, queue, sampler and bind-group layouts are
/// format-independent; pipelines depend on the surface format and are cached
/// lazily per format.
pub struct Gpu {
    pub(crate) instance: wgpu::Instance,
    pub(crate) adapter: wgpu::Adapter,
    pub(crate) device: wgpu::Device,
    pub(crate) queue: wgpu::Queue,
    pub(crate) sampler: wgpu::Sampler,
    pub(crate) bind_group_layout: wgpu::BindGroupLayout,
    pub(crate) mask_layout: wgpu::BindGroupLayout,
    pub(crate) pipelines: Mutex<HashMap<wgpu::TextureFormat, Pipelines>>,
}

impl std::fmt::Debug for Gpu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Gpu").finish_non_exhaustive()
    }
}

static GPU: OnceLock<Arc<Gpu>> = OnceLock::new();

impl Gpu {
    /// Get the shared context, bootstrapping it on the first call.
    ///
    /// The first window's `target` is used both to pick a **surface-compatible**
    /// adapter (so the chosen GPU can actually present to the window — important
    /// on hybrid/multi-GPU machines) and as the surface returned for that first
    /// window's renderer, so we don't create two surfaces for it. Subsequent
    /// calls reuse the context and create a fresh surface from the shared
    /// instance. Renderers are only ever created on the winit main thread, so
    /// there is no creation race.
    pub(crate) async fn shared(
        target: wgpu::SurfaceTarget<'static>,
    ) -> (Arc<Gpu>, wgpu::Surface<'static>) {
        if let Some(gpu) = GPU.get() {
            let surface = gpu
                .instance
                .create_surface(target)
                .expect("create wgpu surface");
            return (gpu.clone(), surface);
        }
        let instance = wgpu::Instance::new(instance_descriptor());
        let surface = instance
            .create_surface(target)
            .expect("create wgpu surface");
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::LowPower,
                force_fallback_adapter: false,
                compatible_surface: Some(&surface),
            })
            .await
            .expect("no compatible GPU adapter");
        let (device, queue) = request_device(&adapter).await;
        let sampler = create_sampler(&device);
        let bind_group_layout = create_bind_group_layout(&device);
        let mask_layout = create_mask_layout(&device);
        let gpu = Arc::new(Gpu {
            instance,
            adapter,
            device,
            queue,
            sampler,
            bind_group_layout,
            mask_layout,
            pipelines: Mutex::new(HashMap::new()),
        });
        // First creation always wins (single-threaded); ignore if already set.
        let _ = GPU.set(gpu.clone());
        (gpu, surface)
    }

    /// Pipelines for `format`, building (and caching) them on first request.
    pub(crate) fn pipelines(&self, format: wgpu::TextureFormat) -> Pipelines {
        self.pipelines
            .lock()
            .unwrap()
            .entry(format)
            .or_insert_with(|| {
                let sprite = Arc::new(create_pipeline(
                    &self.device,
                    &self.bind_group_layout,
                    format,
                ));
                let mask = Arc::new(create_mask_pipeline(
                    &self.device,
                    &self.bind_group_layout,
                    &self.mask_layout,
                    format,
                ));
                Pipelines { sprite, mask }
            })
            .clone()
    }
}

/// Build the wgpu instance descriptor. On **Windows** we force the **DX12**
/// backend: wgpu's default there often selects Vulkan, whose Windows swapchain
/// path stalls for seconds on the operations this app does constantly — surface
/// reconfigure (every window resize), first present after a window is shown, and
/// surface teardown (closing a window). DX12 is the native, well-supported
/// Windows backend and doesn't exhibit those stalls. `WGPU_BACKEND` still
/// overrides at runtime (e.g. `WGPU_BACKEND=vulkan`) for debugging. Other
/// platforms keep wgpu's default (Vulkan on Linux, Metal on macOS).
pub(crate) fn instance_descriptor() -> wgpu::InstanceDescriptor {
    #[allow(unused_mut)]
    let mut desc = wgpu::InstanceDescriptor::new_without_display_handle();
    #[cfg(target_os = "windows")]
    {
        desc.backends = wgpu::Backends::DX12;
    }
    // Honor WGPU_BACKEND / WGPU_* overrides on top of the platform default.
    desc.with_env()
}

// --- shared GPU helpers -----------------------------------------------------

pub(crate) async fn request_device(adapter: &wgpu::Adapter) -> (wgpu::Device, wgpu::Queue) {
    adapter
        .request_device(&wgpu::DeviceDescriptor {
            label: Some("wac device"),
            ..Default::default()
        })
        .await
        .expect("request device")
}

pub(crate) fn create_bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("sprite texture layout"),
        entries: &[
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
        ],
    })
}

pub(crate) fn create_pipeline(
    device: &wgpu::Device,
    bind_group_layout: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    build_pipeline(
        device,
        &[bind_group_layout],
        format,
        "fs_main",
        "sprite pipeline",
    )
}

/// Pipeline for region-shaped windows (`fs_mask`): the same sprite draw, with
/// the coverage mask bound in group 1 so each fragment outside the window shape
/// is discarded.
pub(crate) fn create_mask_pipeline(
    device: &wgpu::Device,
    bind_group_layout: &wgpu::BindGroupLayout,
    mask_layout: &wgpu::BindGroupLayout,
    format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    build_pipeline(
        device,
        &[bind_group_layout, mask_layout],
        format,
        "fs_mask",
        "masked sprite pipeline",
    )
}

pub(crate) fn build_pipeline(
    device: &wgpu::Device,
    bind_group_layouts: &[&wgpu::BindGroupLayout],
    format: wgpu::TextureFormat,
    fs_entry: &str,
    label: &str,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("sprite shader"),
        source: wgpu::ShaderSource::Wgsl(SHADER.into()),
    });
    let groups: Vec<Option<&wgpu::BindGroupLayout>> =
        bind_group_layouts.iter().copied().map(Some).collect();
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("sprite pipeline layout"),
        bind_group_layouts: &groups,
        immediate_size: 0,
    });
    let vertex_layout = wgpu::VertexBufferLayout {
        array_stride: std::mem::size_of::<Vertex>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &wgpu::vertex_attr_array![0 => Float32x2, 1 => Float32x2, 2 => Float32x4],
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(label),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            buffers: &[vertex_layout],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some(fs_entry),
            targets: &[Some(wgpu::ColorTargetState {
                format,
                blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                write_mask: wgpu::ColorWrites::ALL,
            })],
            compilation_options: Default::default(),
        }),
        primitive: wgpu::PrimitiveState::default(),
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}

/// Bind-group layout for the region mask (group 1): just the coverage texture.
/// The sampler comes from group 0, which every sprite draw already binds.
pub(crate) fn create_mask_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("region mask layout"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        }],
    })
}

pub(crate) fn create_sampler(device: &wgpu::Device) -> wgpu::Sampler {
    device.create_sampler(&wgpu::SamplerDescriptor {
        label: Some("nearest sampler"),
        mag_filter: wgpu::FilterMode::Nearest,
        min_filter: wgpu::FilterMode::Nearest,
        ..Default::default()
    })
}
