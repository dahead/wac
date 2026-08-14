//! Headless MilkDrop render-to-PNG — the vis equivalent of wac's `--shot`
//! tools. Renders a `.milk` preset (MD1 or MD2) on the GPU without a window
//! and writes one frame after a warm-up run with synthetic audio.
//!
//! Usage: cargo run -p milkdrop --example md2shot -- <preset.milk> <out.png>
//!            [--frames N] [--size WxH] [--blend <preset2.milk>]
//!
//! `--blend` loads the second preset with the 1.7s user soft cut after the
//! warm-up frames and shoots mid-blend (dual-shader blending check).

use milkdrop::engine::MilkEngine;
use milkdrop::gpu::GpuRenderer;
use milkdrop::preset;
use vis_api::VisData;

fn synth_frame(t: f64) -> VisData {
    let mut d = VisData::default();
    for i in 0..vis_api::VIS_POINTS {
        // A bass-heavy tone with some flutter so levels move.
        let s = (i as f64 * 0.15 + t * 3.0).sin() * (0.55 + 0.4 * (t * 1.3).sin());
        d.waveform[0][i] = (128.0 + s * 90.0) as u8;
        d.waveform[1][i] = (128.0 - s * 90.0) as u8;
    }
    d
}

fn main() {
    let mut args = std::env::args().skip(1);
    let preset_path = args.next().expect("usage: md2shot <preset.milk> <out.png>");
    let out_path = args.next().expect("usage: md2shot <preset.milk> <out.png>");
    let mut frames = 120usize;
    let (mut w, mut h) = (512u32, 384u32);
    let mut blend_preset: Option<String> = None;
    while let Some(flag) = args.next() {
        match flag.as_str() {
            "--frames" => frames = args.next().unwrap().parse().unwrap(),
            "--size" => {
                let v = args.next().unwrap();
                let (a, b) = v.split_once('x').expect("--size WxH");
                w = a.parse().unwrap();
                h = b.parse().unwrap();
            }
            "--blend" => blend_preset = Some(args.next().expect("--blend <preset.milk>")),
            other => panic!("unknown flag {other}"),
        }
    }

    let text =
        String::from_utf8_lossy(&std::fs::read(&preset_path).expect("read preset")).into_owned();
    let mut engine = MilkEngine::new(w as usize, h as usize);
    engine
        .set_preset(preset::parse(&text))
        .expect("preset compiles");

    let mut gpu = GpuRenderer::new_offscreen(w, h).expect("offscreen gpu");
    // Custom textures resolve like the plugin: textures/ beside or inside
    // the preset's own directory, then the directory itself.
    if let Some(dir) = std::path::Path::new(&preset_path).parent() {
        gpu.set_texture_dirs(milkdrop::plugin::texture_dirs(dir));
    }
    let dt = 1.0 / 60.0;
    for i in 0..frames {
        let data = synth_frame(i as f64 * dt);
        let plan = engine.plan(&data, dt);
        let (pre, post) = engine.lists();
        gpu.render(&plan, pre, post, None);
    }
    // Soft-cut to the second preset and shoot mid-blend (~50% through).
    if let Some(second) = blend_preset {
        let text = String::from_utf8_lossy(&std::fs::read(&second).expect("read blend preset"))
            .into_owned();
        engine
            .set_preset_blended(preset::parse(&text), 1.7)
            .expect("blend preset compiles");
        for i in 0..51 {
            let data = synth_frame((frames + i) as f64 * dt);
            let plan = engine.plan(&data, dt);
            let (pre, post) = engine.lists();
            gpu.render(&plan, pre, post, None);
        }
    }
    let rgba = gpu.read_offscreen().expect("readback");
    let img = image::RgbaImage::from_raw(w, h, rgba).expect("image size");
    img.save(&out_path).expect("write png");
    let lit = img.pixels().filter(|p| p.0[0..3] != [0, 0, 0]).count();
    println!("wrote {out_path} ({w}x{h}, {lit} non-black pixels)");
}
