//! Headless AVS render: drive the engine with a synthetic audio frame for N
//! frames and write the final framebuffer to a PNG. The AVS analog of wac's
//! `--shot`, so visuals are checkable without a window or audio device.
//!
//! Usage: `cargo run -p avs --example shot -- [out.png] [frames] [preset.avs]`

use std::f64::consts::PI;

use avs::AvsEngine;
use vis_api::{VIS_POINTS, VisData};

fn synthetic_frame(t: f64) -> VisData {
    let mut d = VisData::default();
    for ch in 0..2 {
        for (i, s) in d.waveform[ch].iter_mut().enumerate() {
            let v = ((i as f64 / VIS_POINTS as f64) * PI * 6.0 + t).sin()
                * (0.6 + 0.4 * (t * 2.0).sin());
            *s = (128.0 + v * 110.0).clamp(0.0, 255.0) as u8;
        }
        for (i, s) in d.spectrum[ch].iter_mut().enumerate() {
            let f = (-(i as f64) / 60.0).exp();
            *s = (f * 220.0 * (0.5 + 0.5 * (t * 3.0).sin())).clamp(0.0, 255.0) as u8;
        }
    }
    d
}

/// Code-built demo presets for visual validation. `demo` = Superscope + Dynamic
/// Movement + trails; `demo-stars` = Starfield + Dot Plane; `demo-osc` = Osc
/// Star/Ring + Bass Spin.
fn demo_preset(which: &str) -> avs::effect::EffectList {
    use avs::effects::{
        BassSpin, DotFountain, DotPlane, DynamicMovement, FadeOut, OscRing, OscStar, Starfield,
        Superscope, Water,
    };
    let mut list = avs::effect::EffectList::new();
    match which {
        "demo-fountain" => {
            list.push(Box::new(FadeOut {
                amount: 14,
                target: 0,
            }));
            list.push(Box::new(DotFountain::default()));
            list.push(Box::new(Water::default()));
            return list;
        }
        "demo-stars" => {
            list.push(Box::new(FadeOut {
                amount: 20,
                target: 0,
            }));
            list.push(Box::new(Starfield::default()));
            list.push(Box::new(DotPlane::default()));
            return list;
        }
        "demo-osc" => {
            list.push(Box::new(FadeOut {
                amount: 16,
                target: 0,
            }));
            list.push(Box::new(BassSpin::default()));
            list.push(Box::new(OscStar::default()));
            list.push(Box::new(OscRing));
            return list;
        }
        _ => {}
    }
    list.push(Box::new(FadeOut {
        amount: 8,
        target: 0,
    }));
    // a circular scope modulated by the waveform
    list.push(Box::new(
        Superscope::from_config(
            "r=i*6.283; d=0.5+v*0.3; x=cos(r)*d; y=sin(r)*d; red=0.2; green=0.8; blue=1; drawmode=1",
            "", "", "n=180",
            vec![],
            2,
            1,
        )
        .unwrap(),
    ));
    // slow rotate + zoom-in warp -> spiral trails
    list.push(Box::new(
        DynamicMovement::from_config(
            "r=r+0.03; d=d*0.985",
            "",
            "",
            "",
            true,
            false,
            24,
            24,
            false,
            false,
            false,
        )
        .unwrap(),
    ));
    list
}

fn main() {
    let mut args = std::env::args().skip(1);
    let out = args.next().unwrap_or_else(|| "avs-shot.png".into());
    let frames: u64 = args.next().and_then(|s| s.parse().ok()).unwrap_or(120);
    let preset = args.next();

    let (w, h) = (512usize, 384usize);
    let mut engine = AvsEngine::new(w, h);
    match preset.as_deref() {
        Some(name) if name.starts_with("demo") => engine.set_preset(demo_preset(name)),
        Some(path) => match avs::preset::load_file(std::path::Path::new(path)) {
            Ok(list) => engine.set_preset(list),
            Err(e) => eprintln!("preset load failed ({e}); using default"),
        },
        None => {}
    }

    let dt = 1.0 / 30.0;
    let mut last: Vec<u32> = Vec::new();
    for f in 0..frames {
        let data = synthetic_frame(f as f64 * dt);
        last = engine.render(&data, dt).to_vec();
    }

    // `picker` mode: overlay a mock preset picker to eyeball the embedded font.
    if preset.as_deref() == Some("picker") {
        for p in last.iter_mut() {
            let dimv = |c: u32| ((c & 0xff) as f32 * 0.30) as u32;
            *p = (dimv(*p >> 16) << 16) | (dimv(*p >> 8) << 8) | dimv(*p);
        }
        avs::font::draw_text(&mut last, w, h, 14, 14, "PRESETS", 0x00FF_FFFF, 2);
        for (i, (name, _)) in avs::builtin_presets::presets().iter().enumerate() {
            let color = if i == 2 { 0x00FF_FFFF } else { 0x00B0_B0B0 };
            avs::font::draw_text(&mut last, w, h, 14, 60 + i as i32 * 24, name, color, 2);
        }
    }

    // 0x00RRGGBB -> RGBA8
    let mut rgba = Vec::with_capacity(w * h * 4);
    for p in &last {
        rgba.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8, 255]);
    }
    image::save_buffer(&out, &rgba, w as u32, h as u32, image::ColorType::Rgba8)
        .expect("write png");
    let lit = last.iter().filter(|&&p| p != 0).count();
    println!("wrote {out} ({w}x{h}, {frames} frames, {lit} lit pixels)");
}
