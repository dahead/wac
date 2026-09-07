//! wgpu rendering (phase: Facade).
//!
//! [`Renderer`] blits skin sprites: BMPs are uploaded as nearest-filtered
//! textures (keyed by sheet filename), and each frame draws a list of [`Sprite`]
//! commands. Coordinates are given in **canvas space** (the skin's logical pixel
//! grid, e.g. 275×116) and converted to clip space on the CPU, so rendering is
//! independent of the physical surface size / HiDPI scale.
//!
//! Sprites go **straight onto the surface in one pass**, scaled by their own
//! geometry: quad edges are snapped to whole device pixels (see
//! [`batch::build_quads`]), which keeps tiled chrome seam-free without the
//! detour through an offscreen canvas-resolution target — that detour cost a
//! full-surface texture per window, a re-allocation on every resize event, and a
//! second nearest resampling of an already-resampled image.
//!
//! [`capture_offscreen`] renders the same sprite list headlessly to RGBA bytes —
//! used to verify compositing without a window/compositor.
//!
//! Stays decoupled from the `skin` crate: textures are uploaded as raw RGBA.

use std::collections::HashMap;
use std::sync::Arc;

mod batch;
mod capture;
mod gpu;

use batch::{TextureEntry, Uploader, begin_clear_pass, build_quads};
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
    /// Region coverage mask as a group-1 bind group, or `None` for a
    /// rectangular window.
    mask_bind: Option<wgpu::BindGroup>,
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
            mask_bind: None,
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
    /// pixel of a `w × h` grid (`255` inside the shape, `0` outside); every sprite
    /// fragment is multiplied by it, so out-of-shape pixels render fully
    /// transparent and the compositor shapes the window. `None` clears it (the
    /// window is rectangular again).
    pub fn set_region_mask(&mut self, coverage: Option<(&[u8], u32, u32)>) {
        self.mask_bind = coverage.and_then(|(cov, w, h)| {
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
            // The bind group keeps texture and view alive (wgpu refcounts).
            let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
            Some(
                self.gpu
                    .device
                    .create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("region mask"),
                        layout: &self.gpu.mask_layout,
                        entries: &[wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&view),
                        }],
                    }),
            )
        });
    }

    /// Whether a region mask is currently applied.
    pub fn has_region_mask(&self) -> bool {
        self.mask_bind.is_some()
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

    /// Draw one frame: every sprite straight onto the surface in a single pass,
    /// scaled by its own snapped geometry. Consecutive sprites sharing a sheet
    /// are merged into one draw call (font glyphs and playlist rows would
    /// otherwise cost a draw each).
    pub fn render(&mut self, sprites: &[Sprite]) {
        use wgpu::CurrentSurfaceTexture as Cst;
        let frame = match self.surface.get_current_texture() {
            Cst::Success(t) => t,
            // Usable this frame; reconfigure so the next one is optimal again.
            Cst::Suboptimal(t) => {
                self.surface.configure(&self.gpu.device, &self.config);
                t
            }
            // A resize invalidates the swapchain. Reconfigure and take the frame
            // straight away — returning here would drop a frame per configure,
            // which is exactly what a live resize delivers.
            Cst::Outdated | Cst::Lost => {
                self.surface.configure(&self.gpu.device, &self.config);
                match self.surface.get_current_texture() {
                    Cst::Success(t) | Cst::Suboptimal(t) => t,
                    other => {
                        tracing::warn!(?other, "no surface after reconfiguration");
                        return;
                    }
                }
            }
            other => {
                tracing::warn!(?other, "dropped frame");
                return;
            }
        };
        let surf_view = frame
            .texture
            .create_view(&wgpu::TextureViewDescriptor::default());

        let canvas = (self.canvas.0.max(1.0), self.canvas.1.max(1.0));
        let surface = (
            self.config.width.max(1) as f32,
            self.config.height.max(1) as f32,
        );
        let (verts, keys) = build_quads(sprites, canvas, surface, |k| {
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

        let mut encoder = self
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("frame encoder"),
            });
        {
            let mut pass = begin_clear_pass(&mut encoder, &surf_view);
            // A region-shaped window draws through the masking pipeline, which
            // reads the coverage mask from group 1 and clears everything outside
            // the shape.
            match &self.mask_bind {
                Some(mask) => {
                    pass.set_pipeline(&self.pipelines.mask);
                    pass.set_bind_group(1, mask, &[]);
                }
                None => pass.set_pipeline(&self.pipelines.sprite),
            }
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
        self.gpu.queue.submit(Some(encoder.finish()));
        frame.present();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::batch::build_quads;
    use crate::gpu::{
        create_bind_group_layout, create_mask_layout, create_mask_pipeline, create_sampler,
        request_device,
    };
    use wgpu::util::DeviceExt;

    /// Draw a 2×2 texture over a 4×4 target (2× scale) and check each corner
    /// keeps its color and orientation. Guards the one-pass sprite path used by
    /// `render`: a flipped uv, wrong blend, or a sampling bug would show here.
    /// Skips silently if no GPU adapter is available (headless CI).
    #[test]
    fn sprite_scales_preserving_orientation_and_color() {
        // TL red, TR green, BL blue, BR white (row-major RGBA).
        #[rustfmt::skip]
        let rgba: [u8; 16] = [
            255, 0, 0, 255,   0, 255, 0, 255,
            0, 0, 255, 255,   255, 255, 255, 255,
        ];
        let sprites = [Sprite::new("t", [0.0, 0.0, 2.0, 2.0], [0.0, 0.0, 4.0, 4.0])];
        let Some(px) = capture_if_gpu(4, 4, &[("t", &rgba, 2, 2)], &sprites) else {
            eprintln!("no GPU adapter; skipping sprite test");
            return;
        };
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

    /// A masked draw must zero out pixels where the mask alpha is 0 and keep
    /// pixels where it's 255. Guards the `fs_mask` shader and the group-1 mask
    /// binding used by region shaping. Skips silently without a GPU adapter.
    #[test]
    fn mask_clips_sprites_to_coverage() {
        let Some(px) = pollster::block_on(masked_draw_2x2()) else {
            eprintln!("no GPU adapter; skipping mask test");
            return;
        };
        let at = |x: usize, y: usize| {
            let i = (y * 2 + x) * 4;
            [px[i], px[i + 1], px[i + 2], px[i + 3]]
        };
        // A white sprite covers the window; the mask covers only the top-left.
        assert_eq!(at(0, 0), [255, 255, 255, 255], "covered texel kept");
        assert_eq!(at(1, 0), [0, 0, 0, 0], "uncovered texel cleared");
        assert_eq!(at(1, 1), [0, 0, 0, 0], "uncovered texel cleared");
    }

    /// Neighbouring tiles must land on the same device pixel where they meet,
    /// at any scale — otherwise the chrome shows a seam (or a doubled column) on
    /// fractional-scale displays. This is what the offscreen scene target used
    /// to buy, and what the snapping in `build_quads` buys instead.
    #[test]
    fn adjacent_tiles_share_their_edge_at_fractional_scale() {
        let tiles: Vec<Sprite> = (0..7)
            .map(|i| {
                let x = i as f32 * 25.0;
                Sprite::new("t", [0.0, 0.0, 25.0, 20.0], [x, 0.0, 25.0, 20.0])
            })
            .collect();
        for scale in [1.0, 1.25, 1.5, 1.75, 2.0, 2.4] {
            let surface = (275.0 * scale, 116.0 * scale);
            let (verts, _) = build_quads(&tiles, (275.0, 116.0), surface, |_| Some((25.0, 20.0)));
            // Vertex 0 of each quad is its top-left, vertex 1 its top-right.
            for i in 1..tiles.len() {
                let left_edge = verts[i * 6].pos[0];
                let previous_right_edge = verts[(i - 1) * 6 + 1].pos[0];
                assert_eq!(
                    left_edge,
                    previous_right_edge,
                    "seam between tile {} and {} at scale {scale}",
                    i - 1,
                    i
                );
            }
        }
    }

    /// A sprite thinner than one device pixel still gets one pixel, so 1px
    /// separators don't vanish when the window is scaled down.
    #[test]
    fn hairlines_survive_downscaling() {
        let line = [Sprite::fill([10.0, 0.0, 1.0, 20.0], NO_TINT)];
        let (verts, _) = build_quads(&line, (275.0, 116.0), (137.0, 58.0), |_| Some((1.0, 1.0)));
        assert!(
            verts[1].pos[0] > verts[0].pos[0],
            "a 1px sprite must keep a non-zero width"
        );
    }

    /// `capture_offscreen`, or `None` when the machine has no GPU adapter.
    fn capture_if_gpu(
        w: u32,
        h: u32,
        textures: &[(&str, &[u8], u32, u32)],
        sprites: &[Sprite],
    ) -> Option<Vec<u8>> {
        let instance = wgpu::Instance::default();
        pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions::default()))
            .ok()?;
        Some(capture_offscreen(w, h, textures, sprites))
    }

    /// Draw a white sprite over a 2×2 target through a 2×2 mask (TL covered).
    async fn masked_draw_2x2() -> Option<Vec<u8>> {
        let instance = wgpu::Instance::default();
        let adapter = instance
            .request_adapter(&wgpu::RequestAdapterOptions::default())
            .await
            .ok()?;
        let (device, queue) = request_device(&adapter).await;
        let format = wgpu::TextureFormat::Rgba8Unorm;
        let tex_layout = create_bind_group_layout(&device);
        let mask_layout = create_mask_layout(&device);
        let pipeline = create_mask_pipeline(&device, &tex_layout, &mask_layout, format);
        let sampler = create_sampler(&device);

        let white = Uploader {
            device: &device,
            queue: &queue,
            layout: &tex_layout,
            sampler: &sampler,
        }
        .upload("white", &[255; 4], 1, 1);
        // Mask: TL alpha 255, others 0 (rgb irrelevant, the shader reads .a).
        #[rustfmt::skip]
        let mask_rgba: [u8; 16] = [
            255, 255, 255, 255,   0, 0, 0, 0,
            0, 0, 0, 0,           0, 0, 0, 0,
        ];
        let mask_view = make_view(&device, &queue, &mask_rgba, 2, 2);
        let mask_bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &mask_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&mask_view),
            }],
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
        let sprites = [Sprite::new(
            "white",
            [0.0, 0.0, 1.0, 1.0],
            [0.0, 0.0, 2.0, 2.0],
        )];
        let (verts, _) = build_quads(&sprites, (2.0, 2.0), (2.0, 2.0), |_| Some((1.0, 1.0)));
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
            pass.set_bind_group(0, &white, &[]);
            pass.set_bind_group(1, &mask_bind, &[]);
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
}
