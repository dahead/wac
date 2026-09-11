use std::path::Path;
use std::time::Duration;

use audio::AudioEngine;
use skin::Skin;

use crate::cli::env_flag;
use crate::eq_window;
use crate::main_window::{self, Action, CANVAS_H, CANVAS_W, Ui};
use crate::menu;
use crate::playlist_window;
use crate::prefs_window;
use crate::settings_window;
use crate::tracks::font_alpha_mask;

/// `--probe`: decode a file fully and report stats + display tags.
pub(crate) fn do_probe(path: &Path) {
    let meta = audio::read_meta(path);
    tracing::info!(
        title = ?meta.title,
        artist = ?meta.artist,
        album = ?meta.album,
        duration = ?meta.duration,
        "tags"
    );
    match audio::probe(path) {
        Ok(s) => tracing::info!(
            rate = s.sample_rate,
            channels = s.channels,
            frames = s.frames,
            secs = s.decoded_secs,
            peak = s.peak,
            "probe ok"
        ),
        Err(e) => tracing::error!(error = %e, "probe failed"),
    }
}

/// `--selftest`: exercise play/pause/seek/volume on the full engine and report
/// the play position at each step (so audio flow can be verified without ears).
pub(crate) fn do_selftest(path: &Path) {
    let engine = match AudioEngine::new(Vec::new(), None, None) {
        Ok(e) => e,
        Err(e) => {
            tracing::error!(error = %e, "selftest: audio init failed");
            return;
        }
    };
    let nap = |ms| std::thread::sleep(Duration::from_millis(ms));

    engine.set_volume(0.3);
    engine.load(path);
    engine.play();
    nap(500);
    let after_play = engine.position_secs(); // ~0.5
    // The visualizer tap should carry signal while playing.
    let tap_peak = engine
        .peek_samples(512)
        .iter()
        .fold(0.0f32, |m, s| m.max(s.abs()));

    engine.pause();
    nap(300);
    let after_pause = engine.position_secs(); // ~unchanged from after_play

    engine.seek(2.0);
    engine.play();
    nap(500);
    let after_seek = engine.position_secs(); // ~2.5

    // DSP: list plugins, then enable the Gain plugin and confirm the level drops.
    let plugins = engine.dsp_plugins();
    let tap = || {
        engine
            .peek_samples(512)
            .iter()
            .fold(0.0f32, |m, s| m.max(s.abs()))
    };
    engine.seek(0.0);
    nap(300);
    let peak_dsp_off = tap();
    engine.set_dsp_enabled(0, true); // Gain (-6 dB)
    nap(900); // wait out the ~0.5s buffer so gained audio reaches the tap
    let peak_dsp_on = tap();

    tracing::info!(
        after_play,
        after_pause,
        after_seek,
        tap_peak,
        volume = engine.volume(),
        duration = engine.duration_secs(),
        plugins = ?plugins,
        peak_dsp_off,
        peak_dsp_on,
        underruns = ?engine.underruns(),
        callbacks = ?engine.callback_timing(),
        "selftest"
    );
}

/// Render the main window once headlessly and write it to `path` as a PNG.
pub(crate) fn save_screenshot(skin: &Skin, path: &std::path::Path, pressed: Option<Action>) {
    let textures: Vec<(&str, &[u8], u32, u32)> = skin
        .bitmaps
        .iter()
        .map(|(k, b)| (*k, b.rgba.as_slice(), b.width, b.height))
        .collect();
    let ui = Ui {
        pressed,
        volume: 0.78,
        position: 0.33,
        has_track: true,
        ..Ui::default()
    };
    let mut sprites = main_window::frame_sprites(&ui);
    // Draw a synthetic spectrum so the visualizer is visible without playback.
    let bars: Vec<f32> = (0..main_window::VIS_BARS)
        .map(|b| 0.5 + 0.45 * (b as f32 * 0.8).sin())
        .collect();
    // Synthetic peak-hold caps hovering just above the bars.
    let peaks: Vec<f32> = bars.iter().map(|v| (v + 0.12).min(1.0)).collect();
    main_window::visualizer_sprites(
        &mut sprites,
        main_window::VizMode::Spectrum,
        &bars,
        &peaks,
        &[],
        &skin.viscolor,
    );
    let c = skin.pledit.normal;
    main_window::display_sprites(
        &mut sprites,
        &main_window::Display {
            title: "wac - it really whips the llama's ass",
            title_color: [
                c[0] as f32 / 255.0,
                c[1] as f32 / 255.0,
                c[2] as f32 / 255.0,
                1.0,
            ],
            title_alpha: 1.0,
            marquee_px: 0.0,
            time_secs: 95, // 1:35
            time_negative: env_flag("WAC_TIME_NEG"),
            state: main_window::PlayState::Playing,
            stereo: true,
            working: env_flag("WAC_WORKING"),
            bitrate_kbps: 128,
            sample_rate_hz: 44_100,
            position: 0.0,
            has_track: true,
        },
    );
    let w = CANVAS_W as u32;
    let h = CANVAS_H as u32;
    // Shape the window to the skin's "normal" region (transparent outside it).
    let rgba = match skin.region.coverage_mask("normal", w, h) {
        Some(mask) => render::capture_offscreen_masked(w, h, &textures, &sprites, &mask),
        None => render::capture_offscreen(w, h, &textures, &sprites),
    };
    image::save_buffer(path, &rgba, w, h, image::ColorType::Rgba8).expect("write png");
    tracing::info!(path = %path.display(), "wrote screenshot");
}

/// Render the EQ window once headlessly (with a sample gain curve) to a PNG.
/// The EQ graph line gradient as render tints (empty ⇒ eq_window uses a flat color).
pub(crate) fn eq_graph_colors_f32(skin: &Skin) -> Vec<[f32; 4]> {
    skin.eq_graph_colors()
        .into_iter()
        .map(|c| {
            [
                c[0] as f32 / 255.0,
                c[1] as f32 / 255.0,
                c[2] as f32 / 255.0,
                c[3] as f32 / 255.0,
            ]
        })
        .collect()
}

pub(crate) fn save_eq_screenshot(skin: &Skin, path: &std::path::Path) {
    let textures: Vec<(&str, &[u8], u32, u32)> = skin
        .bitmaps
        .iter()
        .map(|(k, b)| (*k, b.rgba.as_slice(), b.width, b.height))
        .collect();
    let ui = eq_window::Ui {
        enabled: true,
        auto: false,
        preamp_db: 6.0,
        gains_db: [12.0, 9.0, 4.0, 0.0, -4.0, -8.0, -4.0, 2.0, 7.0, 11.0],
        dragging: None,
        presets_open: false,
    };
    let colors = eq_graph_colors_f32(skin);
    let mut sprites = eq_window::frame_sprites(
        &eq_window::Ui {
            presets_open: env_flag("WAC_EQ_PRESETS"),
            ..ui
        },
        &colors,
    );
    // Optionally render the presets dropdown open, to verify it fits the window.
    if env_flag("WAC_EQ_PRESETS") {
        let items = eq_window::PRESET_TABLE
            .iter()
            .enumerate()
            .map(|(i, (label, _))| menu::Item {
                label,
                action: i,
                enabled: true,
            })
            .collect();
        let m = menu::Menu::compact(217.0, 30.0, items, (CANVAS_W, CANVAS_H));
        sprites.extend(m.sprites());
    }
    let w = CANVAS_W as u32;
    let h = CANVAS_H as u32;
    let rgba = render::capture_offscreen(w, h, &textures, &sprites);
    image::save_buffer(path, &rgba, w, h, image::ColorType::Rgba8).expect("write png");
    tracing::info!(path = %path.display(), "wrote EQ screenshot");
}

/// Render the playlist window once headlessly (with sample tracks) to a PNG.
pub(crate) fn save_pl_screenshot(skin: &Skin, path: &std::path::Path) {
    // The font must be a tintable alpha mask, like the live upload path.
    let font_mask = skin
        .bitmap(skin::font::SHEET)
        .map(|b| font_alpha_mask(&b.rgba));
    let textures: Vec<(&str, &[u8], u32, u32)> = skin
        .bitmaps
        .iter()
        .map(|(k, b)| {
            let bytes = if *k == skin::font::SHEET {
                font_mask.as_deref().unwrap_or(&b.rgba)
            } else {
                b.rgba.as_slice()
            };
            (*k, bytes, b.width, b.height)
        })
        .collect();

    let mut titles: Vec<String> = vec!["winamp - it really whips the llama's ass".to_string()];
    titles.extend((1..=24).map(|n| format!("{n:02} - track number {n}")));
    let selected = [false, false, true, false, false];
    let durations: Vec<Option<f64>> = (0..titles.len())
        .map(|i| Some(60.0 + i as f64 * 17.0))
        .collect();
    let total: f64 = durations.iter().flatten().sum();
    let ui = playlist_window::Ui {
        titles: &titles,
        current: Some(1),
        selected: &selected,
        durations: &durations,
        total_secs: total,
        scroll: 0,
        scrolling: false,
        colors: playlist_window::Colors::from_pledit(&skin.pledit),
    };
    // Show the Add flyout open (hovering "Add File") to exercise the menu render.
    // Size can be overridden (WAC_PL_W/WAC_PL_H) to verify resized chrome tiling.
    let env_px = |k: &str, d: f32| {
        std::env::var(k)
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(d)
    };
    let pw = env_px("WAC_PL_W", playlist_window::MIN_W).max(playlist_window::MIN_W);
    let ph = env_px("WAC_PL_H", playlist_window::MIN_H).max(playlist_window::MIN_H);
    let sprites =
        playlist_window::frame_sprites(&ui, pw, ph, Some(playlist_window::PlButton::Add), Some(2));
    let w = pw as u32;
    let h = ph as u32;
    let rgba = render::capture_offscreen(w, h, &textures, &sprites);
    image::save_buffer(path, &rgba, w, h, image::ColorType::Rgba8).expect("write png");
    tracing::info!(path = %path.display(), "wrote playlist screenshot");
}

/// Render the prefs (DSP plugins) window once headlessly to a PNG.
pub(crate) fn save_prefs_screenshot(skin: &Skin, path: &std::path::Path) {
    let font_mask = skin
        .bitmap(skin::font::SHEET)
        .map(|b| font_alpha_mask(&b.rgba));
    let textures: Vec<(&str, &[u8], u32, u32)> = skin
        .bitmaps
        .iter()
        .map(|(k, b)| {
            let bytes = if *k == skin::font::SHEET {
                font_mask.as_deref().unwrap_or(&b.rgba)
            } else {
                b.rgba.as_slice()
            };
            (*k, bytes, b.width, b.height)
        })
        .collect();
    let names = [
        "Gain (-6 dB)",
        "Bass Boost",
        "Treble Boost",
        "Overdrive",
        "Bitcrusher",
        "Echo",
        "Chorus",
        "Flanger",
        "Phaser",
        "Reverb",
        "Compressor",
        "Limiter",
        "Noise Gate",
    ];
    let plugins: Vec<(String, bool)> = names
        .iter()
        .enumerate()
        .map(|(i, n)| (n.to_string(), i % 3 == 0))
        .collect();
    // Sample params for the selected plugin (Overdrive), to exercise the panel.
    let params = [
        audio::Param::new("Drive", 3.0, 1.0, 20.0, 0.5, ""),
        audio::Param::new("Mix", 0.5, 0.0, 1.0, 0.05, ""),
    ];
    // WAC_PREFS_EMPTY renders the "no selection" state (cleared params panel).
    let empty = env_flag("WAC_PREFS_EMPTY");
    let ui = prefs_window::Ui {
        plugins: &plugins,
        selected: if empty { None } else { Some(3) },
        scroll: 0,
        params: if empty { &[] } else { &params },
    };
    let sprites = prefs_window::frame_sprites(&ui);
    let w = prefs_window::W as u32;
    let h = prefs_window::H as u32;
    let rgba = render::capture_offscreen(w, h, &textures, &sprites);
    image::save_buffer(path, &rgba, w, h, image::ColorType::Rgba8).expect("write png");
    tracing::info!(path = %path.display(), "wrote prefs screenshot");
}

/// Render the (non-skinned) settings panel once headlessly to a PNG.
pub(crate) fn save_settings_screenshot(skin: &Skin, path: &std::path::Path) {
    let font_mask = skin
        .bitmap(skin::font::SHEET)
        .map(|b| font_alpha_mask(&b.rgba));
    let textures: Vec<(&str, &[u8], u32, u32)> = skin
        .bitmaps
        .iter()
        .map(|(k, b)| {
            let bytes = if *k == skin::font::SHEET {
                font_mask.as_deref().unwrap_or(&b.rgba)
            } else {
                b.rgba.as_slice()
            };
            (*k, bytes, b.width, b.height)
        })
        .collect();
    let ui = settings_window::Ui {
        volume: 0.8,
        eq_on: true,
        replaygain: "TRACK",
        replaygain_preamp: 0.0,
        clip_guard: true,
        dither: true,
        shuffle: true,
        repeat: false,
        viz: "SPECTRUM",
        vis_plugin: "AVS",
        remaining: false,
        double_size: false,
        crossfade_secs: 2.0,
        crossfade_manual_secs: 1.0,
        fade_in_secs: 0.5,
        fade_out_stop_secs: 1.0,
        fade_out_pause_secs: 0.2,
        output_buffer_ms: 500,
        output_device: "Composite USB-Device Analog Stereo",
        output_open: true,
        exclusive: false,
        title_format: "ARTIST-TITLE",
        window_snap: true,
        enqueue_by_default: false,
        follow_source_rate: false,
        single_instance: true,
        skin: "base-2.91",
    };
    let sprites = settings_window::frame_sprites(&ui);
    let (w, h) = (settings_window::W as u32, settings_window::H as u32);
    let rgba = render::capture_offscreen(w, h, &textures, &sprites);
    image::save_buffer(path, &rgba, w, h, image::ColorType::Rgba8).expect("write png");
    tracing::info!(path = %path.display(), "wrote settings screenshot");
}
