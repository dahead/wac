use std::collections::HashMap;

use wgpu::util::DeviceExt;

use crate::Sprite;
use crate::WHITE;
use crate::batch::{Uploader, begin_clear_pass, build_quads};
use crate::gpu::{
    create_bind_group_layout, create_pipeline, create_sampler, instance_descriptor, request_device,
};

/// Render `sprites` headlessly into a `canvas_w × canvas_h` RGBA8 image.
///
/// `textures` are `(key, rgba, width, height)`. Returns tightly-packed RGBA8
/// (`canvas_w * canvas_h * 4` bytes). Intended for tests and `--shot` debugging.
pub fn capture_offscreen(
    canvas_w: u32,
    canvas_h: u32,
    textures: &[(&str, &[u8], u32, u32)],
    sprites: &[Sprite],
) -> Vec<u8> {
    pollster::block_on(capture_async(canvas_w, canvas_h, textures, sprites))
}

/// Like [`capture_offscreen`], but multiplies the result by a `canvas_w ×
/// canvas_h` coverage mask (one byte per pixel, `255` inside the window shape).
/// Out-of-shape pixels become transparent — a headless preview of the same
/// shaping the live renderer does via [`crate::Renderer::set_region_mask`].
pub fn capture_offscreen_masked(
    canvas_w: u32,
    canvas_h: u32,
    textures: &[(&str, &[u8], u32, u32)],
    sprites: &[Sprite],
    coverage: &[u8],
) -> Vec<u8> {
    let mut rgba = capture_offscreen(canvas_w, canvas_h, textures, sprites);
    for (px, &c) in rgba.chunks_exact_mut(4).zip(coverage) {
        let f = c as u32;
        for ch in px {
            *ch = (*ch as u32 * f / 255) as u8;
        }
    }
    rgba
}

async fn capture_async(
    canvas_w: u32,
    canvas_h: u32,
    textures: &[(&str, &[u8], u32, u32)],
    sprites: &[Sprite<'_>],
) -> Vec<u8> {
    let instance = wgpu::Instance::new(instance_descriptor());
    let adapter = instance
        .request_adapter(&wgpu::RequestAdapterOptions::default())
        .await
        .expect("no GPU adapter for offscreen capture");
    let (device, queue) = request_device(&adapter).await;

    let format = wgpu::TextureFormat::Rgba8Unorm;
    let bind_group_layout = create_bind_group_layout(&device);
    let pipeline = create_pipeline(&device, &bind_group_layout, format);
    let sampler = create_sampler(&device);

    let target = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("offscreen target"),
        size: wgpu::Extent3d {
            width: canvas_w,
            height: canvas_h,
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

    let uploader = Uploader {
        device: &device,
        queue: &queue,
        layout: &bind_group_layout,
        sampler: &sampler,
    };
    let mut texmap: HashMap<&str, (wgpu::BindGroup, (f32, f32))> = HashMap::new();
    for (key, rgba, w, h) in textures {
        let bind_group = uploader.upload(key, rgba, *w, *h);
        texmap.insert(key, (bind_group, (*w as f32, *h as f32)));
    }
    // Built-in white pixel for tinted solid fills.
    texmap.insert(
        WHITE,
        (
            uploader.upload(WHITE, &[255, 255, 255, 255], 1, 1),
            (1.0, 1.0),
        ),
    );

    let canvas = (canvas_w as f32, canvas_h as f32);
    // Headless capture renders at canvas resolution, so surface == canvas.
    let (verts, keys) = build_quads(sprites, canvas, canvas, |k| {
        texmap.get(k).map(|(_, sz)| *sz)
    });
    let vbuf = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("offscreen vertices"),
        contents: bytemuck::cast_slice(&verts),
        usage: wgpu::BufferUsages::VERTEX,
    });

    // Readback rows must be aligned to COPY_BYTES_PER_ROW_ALIGNMENT (256).
    let unpadded = canvas_w * 4;
    let align = wgpu::COPY_BYTES_PER_ROW_ALIGNMENT;
    let padded = unpadded.div_ceil(align) * align;
    let readback = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("readback"),
        size: (padded * canvas_h) as u64,
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });

    let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
        label: Some("offscreen encoder"),
    });
    {
        let mut pass = begin_clear_pass(&mut encoder, &target_view);
        pass.set_pipeline(&pipeline);
        pass.set_vertex_buffer(0, vbuf.slice(..));
        for (i, key) in keys.iter().enumerate() {
            let Some((bind_group, _)) = texmap.get(*key) else {
                continue;
            };
            let base = (i * 6) as u32;
            pass.set_bind_group(0, bind_group, &[]);
            pass.draw(base..base + 6, 0..1);
        }
    }
    encoder.copy_texture_to_buffer(
        target.as_image_copy(),
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded),
                rows_per_image: Some(canvas_h),
            },
        },
        wgpu::Extent3d {
            width: canvas_w,
            height: canvas_h,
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
    let mut out = Vec::with_capacity((unpadded * canvas_h) as usize);
    for row in 0..canvas_h {
        let start = (row * padded) as usize;
        out.extend_from_slice(&data[start..start + unpadded as usize]);
    }
    drop(data);
    readback.unmap();
    out
}
