use crate::{NO_TINT, Sprite};

#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(crate) struct Vertex {
    pub(crate) pos: [f32; 2],
    pub(crate) uv: [f32; 2],
    pub(crate) color: [f32; 4],
}

pub(crate) struct TextureEntry {
    pub(crate) bind_group: wgpu::BindGroup,
    pub(crate) width: f32,
    pub(crate) height: f32,
}

/// Offscreen canvas-resolution render target. Sprites are drawn here at an
/// integer 1:1 skin-pixel grid (so tiled chrome seams land on whole pixels),
/// then blitted to the surface as one continuous texture. This decouples
/// tiling from window scaling, so fractional HiDPI no longer seams the tiles.
pub(crate) struct SceneTarget {
    pub(crate) view: wgpu::TextureView,
    pub(crate) bind_group: wgpu::BindGroup,
    pub(crate) size: (u32, u32),
}

/// Bundles the GPU handles needed to turn RGBA bytes into texture bind groups.
pub(crate) struct Uploader<'a> {
    pub(crate) device: &'a wgpu::Device,
    pub(crate) queue: &'a wgpu::Queue,
    pub(crate) layout: &'a wgpu::BindGroupLayout,
    pub(crate) sampler: &'a wgpu::Sampler,
}

impl Uploader<'_> {
    /// Create a texture + bind group from RGBA bytes. The returned texture is
    /// kept alive internally by the bind group (wgpu refcounts resources).
    pub(crate) fn upload(
        &self,
        key: &str,
        rgba: &[u8],
        width: u32,
        height: u32,
    ) -> wgpu::BindGroup {
        let size = wgpu::Extent3d {
            width,
            height,
            depth_or_array_layers: 1,
        };
        let texture = self.device.create_texture(&wgpu::TextureDescriptor {
            label: Some(key),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        self.queue.write_texture(
            texture.as_image_copy(),
            rgba,
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(4 * width),
                rows_per_image: Some(height),
            },
            size,
        );
        let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
        self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(key),
            layout: self.layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::Sampler(self.sampler),
                },
            ],
        })
    }
}

pub(crate) fn begin_clear_pass<'e>(
    encoder: &'e mut wgpu::CommandEncoder,
    view: &'e wgpu::TextureView,
) -> wgpu::RenderPass<'e> {
    encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: Some("sprite pass"),
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view,
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: wgpu::StoreOp::Store,
            },
        })],
        depth_stencil_attachment: None,
        timestamp_writes: None,
        occlusion_query_set: None,
        multiview_mask: None,
    })
}

/// Six vertices for a fullscreen clip-space quad sampling the whole scene
/// texture, untinted — used to blit the scene onto the surface.
pub(crate) fn blit_quad() -> [Vertex; 6] {
    let c = NO_TINT;
    let tl = Vertex {
        pos: [-1.0, 1.0],
        uv: [0.0, 0.0],
        color: c,
    };
    let tr = Vertex {
        pos: [1.0, 1.0],
        uv: [1.0, 0.0],
        color: c,
    };
    let br = Vertex {
        pos: [1.0, -1.0],
        uv: [1.0, 1.0],
        color: c,
    };
    let bl = Vertex {
        pos: [-1.0, -1.0],
        uv: [0.0, 1.0],
        color: c,
    };
    [tl, tr, br, tl, br, bl]
}

/// Build 6 vertices per sprite (two triangles), converting canvas px → clip space
/// and texture px → uv. Returns vertices and the parallel list of sheet keys.
pub(crate) fn build_quads<'a>(
    sprites: &[Sprite<'a>],
    canvas: (f32, f32),
    tex_size: impl Fn(&str) -> Option<(f32, f32)>,
) -> (Vec<Vertex>, Vec<&'a str>) {
    let (cw, ch) = canvas;
    let mut verts = Vec::with_capacity(sprites.len() * 6);
    let mut keys = Vec::with_capacity(sprites.len());
    for s in sprites {
        let Some((tw, th)) = tex_size(s.sheet) else {
            continue;
        };
        let [dx, dy, dw, dh] = s.dst;
        let [sx, sy, sw, sh] = s.src;
        let x0 = dx / cw * 2.0 - 1.0;
        let x1 = (dx + dw) / cw * 2.0 - 1.0;
        let y0 = 1.0 - dy / ch * 2.0;
        let y1 = 1.0 - (dy + dh) / ch * 2.0;
        let u0 = sx / tw;
        let u1 = (sx + sw) / tw;
        let v0 = sy / th;
        let v1 = (sy + sh) / th;
        let c = s.tint;
        let tl = Vertex {
            pos: [x0, y0],
            uv: [u0, v0],
            color: c,
        };
        let tr = Vertex {
            pos: [x1, y0],
            uv: [u1, v0],
            color: c,
        };
        let br = Vertex {
            pos: [x1, y1],
            uv: [u1, v1],
            color: c,
        };
        let bl = Vertex {
            pos: [x0, y1],
            uv: [u0, v1],
            color: c,
        };
        verts.extend_from_slice(&[tl, tr, br, tl, br, bl]);
        keys.push(s.sheet);
    }
    (verts, keys)
}
