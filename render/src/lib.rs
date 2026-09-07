//! wgpu rendering (phase: Facade).
//!
//! [`Renderer`] blits skin sprites: BMPs are uploaded as nearest-filtered
//! textures (keyed by sheet filename), and each frame draws a list of [`Sprite`]
//! commands. Coordinates are given in **canvas space** (the skin's logical pixel
//! grid, e.g. 275×116) and converted to clip space on the CPU, so rendering is
//! independent of the physical surface size / HiDPI scale.
//!
//! [`capture_offscreen`] renders the same sprite list headlessly to RGBA bytes —
//! used to verify compositing without a window/compositor.
//!
//! Stays decoupled from the `skin` crate: textures are uploaded as raw RGBA.

use std::collections::HashMap;
use std::sync::Arc;

use wgpu::util::DeviceExt;

mod batch;
mod capture;
mod gpu;

use batch::{SceneTarget, TextureEntry, Uploader, begin_clear_pass, blit_quad, build_quads};
use gpu::{Gpu, Pipelines};

pub use capture::{capture_offscreen, capture_offscreen_masked};

/// Texture key for a built-in 1×1 white pixel, for drawing solid (tinted) fills.
pub const WHITE: &str = "__white__";

/// An RGBA tint that leaves the texture unchanged.
pub const NO_TINT: [f32; 4] = [1.0, 1.0, 1.0, 1.0];

/// One sprite to draw: a source rect in a named sheet, blitted to a canvas rect.
#[derive(Debug, Clone, Copy)]
pub struct Sprite<'a> {
    /// Texture key (sheet filename, e.g. `"CBUTTONS.BMP"`).
    pub sheet: &'a str,
    /// Source rect in texture pixels: `[x, y, w, h]`.
    pub src: [f32; 4],
    /// Destination rect in canvas pixels: `[x, y, w, h]`.
    pub dst: [f32; 4],
    /// RGBA multiplied with the sampled texel ([`NO_TINT`] for none). Combine
    /// with [`WHITE`] to draw solid colored rectangles.
    pub tint: [f32; 4],
}

impl<'a> Sprite<'a> {
    /// A sprite drawn with its texture colors unchanged.
    pub fn new(sheet: &'a str, src: [f32; 4], dst: [f32; 4]) -> Self {
        Self {
            sheet,
            src,
            dst,
            tint: NO_TINT,
        }
    }

    /// A solid `tint`-colored rectangle at `dst` (uses the built-in white pixel).
    pub fn fill(dst: [f32; 4], tint: [f32; 4]) -> Self {
        Self {
            sheet: WHITE,
            src: [0.0, 0.0, 1.0, 1.0],
            dst,
            tint,
        }
    }
}

/// Owns the GPU resources for one window's surface and its uploaded skin
/// textures. The device/queue/sampler/layouts/pipelines live in the shared
/// [`Gpu`]; only the surface, its config, and per-window textures are unique.
pub struct Renderer {
    gpu: Arc<Gpu>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
    /// Pipelines matching `config.format` (cloned handles from the shared `Gpu`).
    pipelines: Pipelines,
    textures: HashMap<String, TextureEntry>,
    /// Logical skin-space canvas size used to map sprite coords to clip space.
    canvas: (f32, f32),
    /// Cached offscreen scene target, re-created when the canvas size changes.
    scene: Option<SceneTarget>,
    /// Region coverage mask (texture view), or `None` for a rectangular window.
    region_mask: Option<wgpu::TextureView>,
    /// Cached mask-pass bind group (scene + mask); rebuilt when either changes.
    mask_bind: Option<wgpu::BindGroup>,
    /// The constant fullscreen blit quad, uploaded once.
    blit_vbuf: wgpu::Buffer,
    /// Persistent sprite vertex buffer, grown as needed and refilled per frame
    /// via `queue.write_buffer` (avoids a buffer allocation every frame).
    sprite_vbuf: wgpu::Buffer,
    /// Allocated size of `sprite_vbuf` in bytes.
    sprite_vbuf_cap: u64,
}

impl std::fmt::Debug for Renderer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Renderer")
            .field("canvas", &self.canvas)
            .field("textures", &self.textures.len())
            .finish_non_exhaustive()
    }
}

impl Renderer {
    /// Create a renderer for a surface target (e.g. `Arc<winit::window::Window>`).
    ///
    /// `phys_*` is the surface size in physical pixels; `canvas_*` is the skin's
    /// logical pixel grid that sprite coordinates are expressed in.
    pub fn new(
        target: impl Into<wgpu::SurfaceTarget<'static>>,
        phys_w: u32,
        phys_h: u32,
        canvas_w: f32,
        canvas_h: f32,
    ) -> Self {
        pollster::block_on(Self::new_async(
            target,
            phys_w.max(1),
            phys_h.max(1),
            canvas_w,
            canvas_h,
        ))
    }

    async fn new_async(
        target: impl Into<wgpu::SurfaceTarget<'static>>,
        phys_w: u32,
        phys_h: u32,
        canvas_w: f32,
        canvas_h: f32,
    ) -> Self {
        let (gpu, surface) = Gpu::shared(target.into()).await;

        let caps = surface.get_capabilities(&gpu.adapter);
        let format = [
            wgpu::TextureFormat::Bgra8Unorm,
            wgpu::TextureFormat::Rgba8Unorm,
            wgpu::TextureFormat::Bgra8UnormSrgb,
            wgpu::TextureFormat::Rgba8UnormSrgb,
        ]
        .into_iter()
        .find(|f| caps.formats.contains(f))
        .unwrap_or(caps.formats[0]);
        let alpha_mode = [
            wgpu::CompositeAlphaMode::PreMultiplied,
            wgpu::CompositeAlphaMode::PostMultiplied,
        ]
        .into_iter()
        .find(|m| caps.alpha_modes.contains(m))
        .unwrap_or(caps.alpha_modes[0]);

        let config = wgpu::SurfaceConfiguration {
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            format,
            width: phys_w,
            height: phys_h,
            present_mode: wgpu::PresentMode::AutoVsync,
            desired_maximum_frame_latency: 2,
            alpha_mode,
            view_formats: vec![],
        };
        surface.configure(&gpu.device, &config);

        let pipelines = gpu.pipelines(format);
        let blit = blit_quad();
        let blit_vbuf = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("blit vertices"),
                contents: bytemuck::cast_slice(&blit),
                usage: wgpu::BufferUsages::VERTEX,
            });
        let sprite_vbuf_cap = 4096;
        let sprite_vbuf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sprite vertices"),
            size: sprite_vbuf_cap,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut this = Self {
            gpu,
            surface,
            config,
            pipelines,
            textures: HashMap::new(),
            canvas: (canvas_w, canvas_h),
            scene: None,
            region_mask: None,
            mask_bind: None,
            blit_vbuf,
            sprite_vbuf,
            sprite_vbuf_cap,
        };
        // Built-in 1×1 white pixel for tinted solid fills.
        this.upload_texture(WHITE, &[255, 255, 255, 255], 1, 1);
        this
    }

    /// Upload (or replace) a texture under `key` from tightly-packed RGBA8 bytes.
    pub fn upload_texture(&mut self, key: &str, rgba: &[u8], width: u32, height: u32) {
        let bind_group = Uploader {
            device: &self.gpu.device,
            queue: &self.gpu.queue,
            layout: &self.gpu.bind_group_layout,
            sampler: &self.gpu.sampler,
        }
        .upload(key, rgba, width, height);
        self.textures.insert(
            key.to_string(),
            TextureEntry {
                bind_group,
                width: width as f32,
                height: height as f32,
            },
        );
    }

    /// Change the logical canvas size that sprite coordinates map into (e.g.
    /// when a window collapses to shade mode).
    pub fn set_canvas(&mut self, width: f32, height: f32) {
        self.canvas = (width, height);
    }

    /// The logical canvas size that sprite coordinates currently map into.
    pub fn canvas(&self) -> (f32, f32) {
        self.canvas
    }

    /// Set (or clear) the window-shape coverage mask. `coverage` is one byte per
    /// pixel of a `w × h` grid (`255` inside the shape, `0` outside); the scene
    /// is multiplied by it on the final blit, so out-of-shape pixels render fully
    /// transparent and the compositor shapes the window. `None` clears it (the
    /// window is rectangular again).
    pub fn set_region_mask(&mut self, coverage: Option<(&[u8], u32, u32)>) {
        self.region_mask = coverage.and_then(|(cov, w, h)| {
            if cov.len() < (w * h) as usize {
                return None;
            }
            // Expand coverage to RGBA8 (white, alpha = coverage) so the existing
            // uploader can handle it; the shader reads the alpha channel.
            let mut rgba = Vec::with_capacity((w * h * 4) as usize);
            for &c in &cov[..(w * h) as usize] {
                rgba.extend_from_slice(&[255, 255, 255, c]);
            }
            let texture = self.gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some("region mask"),
                size: wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            self.gpu.queue.write_texture(
                texture.as_image_copy(),
                &rgba,
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(4 * w),
                    rows_per_image: Some(h),
                },
                wgpu::Extent3d {
                    width: w,
                    height: h,
                    depth_or_array_layers: 1,
                },
            );
            // The view keeps the texture alive (wgpu refcounts resources).
            Some(texture.create_view(&wgpu::TextureViewDescriptor::default()))
        });
        self.mask_bind = None; // rebuilt against the new mask on next render
    }

    /// Whether a region mask is currently applied.
    pub fn has_region_mask(&self) -> bool {
        self.region_mask.is_some()
    }

    /// Reconfigure the surface after a window resize.
    pub fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        self.config.width = width;
        self.config.height = height;
        self.surface.configure(&self.gpu.device, &self.config);
    }

    /// (Re)create the offscreen scene target if its size no longer matches the
    /// integer canvas. Sized to the rounded canvas so sprites land on a whole
    /// skin-pixel grid.
    fn ensure_scene(&mut self, w: u32, h: u32) {
        if self.scene.as_ref().is_some_and(|s| s.size == (w, h)) {
            return;
        }
        let tex = self.gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("scene"),
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: self.config.format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = tex.create_view(&wgpu::TextureViewDescriptor::default());
        // The bind group keeps the texture+view alive (wgpu refcounts).
        let bind_group = self
            .gpu
            .device
            .create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("scene bind group"),
                layout: &self.gpu.bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(&view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.gpu.sampler),
                    },
                ],
            });
        self.scene = Some(SceneTarget {
            view,
            bind_group,
            size: (w, h),
        });
        self.mask_bind = None; // bound the old scene view; rebuild
    }

    /// Draw one frame: sprites into the canvas-resolution scene target, then a
    /// single quad blits the scene to the surface (scaling without seaming).
    pub fn render(&mut self, sprites: &[Sprite]) {
        use wgpu::CurrentSurfaceTexture as Cst;
        let frame = match self.surface.get_current_texture() {
            Cst::Success(t) | Cst::Suboptimal(t) => t,
            Cst::Outdated | Cst::Lost => {
                self.surface.configure(&self.gpu.device, &self.config);
                return;
            }
            other => {
                tracing::warn!(?other, "dropped frame");
                return;
            }
        };
        let surf_view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        // Scene is the integer skin-pixel grid; sprites map 1:1 into it.
        let sw = self.canvas.0.round().max(1.0);
        let sh = self.canvas.1.round().max(1.0);
        self.ensure_scene(sw as u32, sh as u32);

        let (verts, keys) = build_quads(sprites, (sw, sh), |k| {
            self.textures.get(k).map(|t| (t.width, t.height))
        });
        // Refill the persistent sprite vertex buffer (grow when it overflows)
        // instead of allocating a fresh buffer every frame.
        let vdata: &[u8] = bytemuck::cast_slice(&verts);
        if vdata.len() as u64 > self.sprite_vbuf_cap {
            self.sprite_vbuf_cap = (vdata.len() as u64).next_power_of_two();
            self.sprite_vbuf = self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("sprite vertices"),
                size: self.sprite_vbuf_cap,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
        }
        if !vdata.is_empty() {
            self.gpu.queue.write_buffer(&self.sprite_vbuf, 0, vdata);
        }

        // (Re)build the cached mask bind group if the mask or scene changed.
        if self.mask_bind.is_none()
            && let (Some(mask_view), Some(scene)) = (&self.region_mask, &self.scene)
        {
            self.mask_bind = Some(
                self.gpu
                    .device
                    .create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("mask blit bind group"),
                        layout: &self.gpu.mask_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::TextureView(&scene.view),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::Sampler(&self.gpu.sampler),
                            },
                            wgpu::BindGroupEntry {
                                binding: 2,
                                resource: wgpu::BindingResource::TextureView(mask_view),
                            },
                        ],
                    }),
            );
        }

        let scene = self.scene.as_ref().expect("scene created above");
        let mut encoder = self
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame encoder"),
            });
        // Pass 1: sprites → scene (1:1, integer pixels — seam-free tiling).
        // Consecutive sprites sharing a sheet are merged into one draw call
        // (font glyphs and playlist rows otherwise cost a draw each).
        {
            let mut pass = begin_clear_pass(&mut encoder, &scene.view);
            pass.set_pipeline(&self.pipelines.sprite);
            pass.set_vertex_buffer(0, self.sprite_vbuf.slice(..));
            let mut i = 0;
            while i < keys.len() {
                let key = keys[i];
                let mut end = i + 1;
                while end < keys.len() && keys[end] == key {
                    end += 1;
                }
                if let Some(tex) = self.textures.get(key) {
                    pass.set_bind_group(0, &tex.bind_group, &[]);
                    pass.draw((i * 6) as u32..(end * 6) as u32, 0..1);
                }
                i = end;
            }
        }
        // Pass 2: scene → surface (one continuous texture, scaled to fit). With a
        // region mask, use the masking pipeline so out-of-shape pixels go clear.
        {
            let mut pass = begin_clear_pass(&mut encoder, &surf_view);
            pass.set_vertex_buffer(0, self.blit_vbuf.slice(..));
            match &self.mask_bind {
                Some(bind) => {
                    pass.set_pipeline(&self.pipelines.mask);
                    pass.set_bind_group(0, bind, &[]);
                    pass.draw(0..6, 0..1);
                }
                None => {
                    pass.set_pipeline(&self.pipelines.sprite);
                    pass.set_bind_group(0, &scene.bind_group, &[]);
                    pass.draw(0..6, 0..1);
                }
            }
        }
        self.gpu.queue.submit(Some(encoder.finish()));
        frame.present();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::{
        create_bind_group_layout, create_mask_layout, create_mask_pipeline, create_pipeline,
        create_sampler, request_device,
    };

    /// Blit a 2×2 scene to a 4×4 target (2× scale) and check each corner keeps
    /// its color and orientation. Guards the scene→surface blit used by
    /// `render`: a flipped uv, wrong blend, or a sampling bug would show here.
    /// Skips silently if no GPU adapter is available (headless CI).
    #[test]
    fn blit_preserves_orientation_and_color() {
        let Some(px) = pollster::block_on(blit_2x2_to_4x4()) else {
            eprintln!("no GPU adapter; skipping blit test");
            return;
        };
        // px[(x,y)] -> [r,g,b,a]. Corners of the 4×4 target map to the 2×2 scene.
        let at = |x: usize, y: usize| {
            let i = (y * 4 + x) * 4;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };
        assert_eq!(at(0, 0), [255, 0, 0, 255], "top-left should be red");
        assert_eq!(at(3, 0), [0, 255, 0, 255], "top-right should be green");
        assert_eq!(at(0, 3), [0, 0, 255, 255], "bottom-left should be blue");
        assert_eq!(
            at(3, 3),
            [255, 255, 255, 255],
            "bottom-right should be white"
        );
    }

    /// A masked blit must zero out pixels where the mask alpha is 0 and keep
    /// pixels where it's 255. Guards the `fs_mask` shader + mask pipeline used by
    /// region shaping. Skips silently if no GPU adapter is available.
    #[test]
    fn mask_blit_clips_to_coverage() {
        let Some(px) = pollster::block_on(masked_blit_2x2()) else {
            eprintln!("no GPU adapter; skipping mask test");
            return;
        };
        let at = |x: usize, y: usize| {
            let i = (y * 2 + x) * 4;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };
        // Scene is white everywhere; mask covers only the top-left texel.
        assert_eq!(at(0, 0), [255, 255, 255, 255], "covered texel kept");
        assert_eq!(at(1, 0), [0, 0, 0, 0], "uncovered texel cleared");
        assert_eq!(at(1, 1), [0, 0, 0, 0], "uncovered texel cleared");
    }

    /// Blit a 2×2 white scene through a 2×2 mask (TL covered, rest clear).
    async fn masked_blit_2x2() -> Option<Vec<u8>> {
        let instance = wgpu::Instance::default();
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions::default())
            .await
            .ok()?;
        let (device, queue) = request_device(&adapter).await;
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let mask_layout = create_mask_layout(&device);
        let pipeline = create_mask_pipeline(&device, &mask_layout, format);
        let sampler = create_sampler(&device);

        // Scene: all white opaque.
        let scene_tex = make_view(&device, &queue, &[255; 16], 2, 2);
        // Mask: TL alpha 255, others 0 (rgb irrelevant, shader reads .a).
        #[rustfmt::skip]
        let mask_rgba: [u8; 16] = [
            255, 255, 255, 255,   0, 0, 0, 0,
            0, 0, 0, 0,           0, 0, 0, 0,
        ];
        let mask_view = make_view(&device, &queue, &mask_rgba, 2, 2);

        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &mask_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&scene_tex),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(&sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::TextureView(&mask_view),
                },
            ],
        });

        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("mask target"),
            size: wgpu::Extent3d {
                width: 2,
                height: 2,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let target_view = target.create_view(&wgpu::TextureViewDescriptor::default());
        let verts = blit_quad();
        let vbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: None,
            contents: bytemuck::cast_slice(&verts),
            usage: wgpu::BufferUsages::VERTEX,
        });
        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded = (2u32 * 4).div_ceil(align) * align;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (padded * 2) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut encoder =
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        {
            let mut pass = begin_clear_pass(&mut encoder, &target_view);
            pass.set_pipeline(&pipeline);
            pass.set_vertex_buffer(0, vbuf.slice(..));
            pass.set_bind_group(0, &bind, &[]);
            pass.draw(0..6, 0..1);
        }
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(2),
                },
            },
            wgpu::Extent3d {
                width: 2,
                height: 2,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(Some(encoder.finish()));
        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll");
        rx.recv().expect("map channel").expect("map readback");
        let data = slice.get_mapped_range();
        let mut out = Vec::with_capacity(16);
        for row in 0..2 {
            let start = (row * padded) as usize;
            out.extend_from_slice(&data[start..start + 8]);
        }
        drop(data);
        readback.unmap();
        Some(out)
    }

    /// Upload RGBA bytes as a sampled texture view (for the mask test).
    fn make_view(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        rgba: &[u8],
        w: u32,
        h: u32,
    ) -> wgpu::TextureView {
        let tex = device.create_texture(&wgpu::TextureDescriptor {
            label: None,
            size: wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        queue.write_texture(
            tex.as_image_copy(),
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * w),
                rows_per_image: Some(h),
            },
            wgpu::Extent3d {
                width: w,
                height: h,
                depth_or_array_layers: 1,
            },
        );
        tex.create_view(&wgpu::TextureViewDescriptor::default())
    }

    /// Render a 2×2 colored scene, blit it onto a 4×4 target, and read it back.
    async fn blit_2x2_to_4x4() -> Option<Vec<u8>> {
        let instance = wgpu::Instance::default();
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions::default())
            .await
            .ok()?;
        let (device, queue) = request_device(&adapter).await;

        let format = wgpu::TextureFormat::Rgba8Unorm;
        let layout = create_bind_group_layout(&device);
        let pipeline = create_pipeline(&device, &layout, format);
        let sampler = create_sampler(&device);

        // Scene: TL red, TR green, BL blue, BR white (row-major RGBA).
        #[rustfmt::skip]
        let scene_rgba: [u8; 16] = [
            255, 0, 0, 255,   0, 255, 0, 255,
            0, 0, 255, 255,   255, 255, 255, 255,
        ];
        let scene_bind = Uploader {
            device: &device,
            queue: &queue,
            layout: &layout,
            sampler: &sampler,
        }
        .upload("scene", &scene_rgba, 2, 2);

        let target = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("blit target"),
            size: wgpu::Extent3d {
                width: 4,
                height: 4,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let target_view = target.create_view(&wgpu::TextureViewDescriptor::default());

        let verts = blit_quad();
        let vbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("blit verts"),
            contents: bytemuck::cast_slice(&verts),
            usage: wgpu::BufferUsages::VERTEX,
        });

        let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
        let padded = (4u32 * 4).div_ceil(align) * align;
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: (padded * 4) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let mut encoder =
            device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: None });
        {
            let mut pass = begin_clear_pass(&mut encoder, &target_view);
            pass.set_pipeline(&pipeline);
            pass.set_vertex_buffer(0, vbuf.slice(..));
            pass.set_bind_group(0, &scene_bind, &[]);
            pass.draw(0..6, 0..1);
        }
        encoder.copy_texture_to_buffer(
            target.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(padded),
                    rows_per_image: Some(4),
                },
            },
            wgpu::Extent3d {
                width: 4,
                height: 4,
                depth_or_array_layers: 1,
            },
        );
        queue.submit(Some(encoder.finish()));

        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("poll");
        rx.recv().expect("map channel").expect("map readback");

        let data = slice.get_mapped_range();
        let mut out = Vec::with_capacity(64);
        for row in 0..4 {
            let start = (row * padded) as usize;
            out.extend_from_slice(&data[start..start + 16]);
        }
        drop(data);
        readback.unmap();
        Some(out)
    }
}
