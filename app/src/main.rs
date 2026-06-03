//! wac — a Wayland-native, Winamp-skinned MP3 player.
//!
//! Entry point and glue: owns the event loop and the window, and (later) the
//! wiring between skin button hits and audio commands. See `ROADMAP.md`.
//!
//! Phase Facade: load a `.wsz` skin, composite the main window from its sprites,
//! and handle button presses (visible depress + emitted [`Action`]s), title-bar
//! drag, and the close button. Actions are logged for now; audio comes in Playback.

// On Windows, don't attach a console to GUI (release) builds — otherwise a cmd
// window pops up behind the player when launched from Explorer. Debug builds
// keep the console so `tracing` logs are visible during development.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod config;
mod dock;
mod eq_window;
mod eqf;
mod main_window;
mod menu;
mod playlist_window;
mod prefs_window;
mod settings_window;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use audio::{AudioEngine, DspInit};
use main_window::{Action, CANVAS_H, CANVAS_W, Hit, TITLEBAR_H, Ui};
use skin::Skin;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalPosition};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::{Key, ModifiersState, NamedKey};
use winit::window::{ResizeDirection, Window, WindowId};

/// Position-bar/visualizer refresh interval while playing (~20 fps).
const TICK: Duration = Duration::from_millis(50);

/// Max gap between two clicks to count as a double-click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// EQ presets-menu sentinel actions (above any built-in preset index).
const EQ_PRESET_LOAD: usize = usize::MAX;
const EQ_PRESET_SAVE: usize = usize::MAX - 1;

/// Owned snapshot of the main display's dynamic content, so the normal and
/// shade renders can both build a (borrowing) [`main_window::Display`] from it.
struct MainDisplayState {
    title: String,
    title_color: [f32; 4],
    time_secs: u32,
    time_negative: bool,
    state: main_window::PlayState,
    bitrate_kbps: u32,
    sample_rate_hz: u32,
}

/// Delay before a held parameter stepper starts auto-repeating, then the repeat
/// interval (key-repeat feel).
const REPEAT_DELAY: Duration = Duration::from_millis(350);
const REPEAT_INTERVAL: Duration = Duration::from_millis(90);

const DEFAULT_SKIN: &str = "skins/base-2.91.wsz";

/// True if the named environment variable is set (used for `WAC_*` debug flags).
fn env_flag(key: &str) -> bool {
    std::env::var_os(key).is_some()
}

fn main() {
    init_tracing();
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "wac starting");

    let args = Args::parse();

    // Debug: decode a file and print stats (no audio device, no window).
    if let Some(path) = &args.probe {
        do_probe(path);
        return;
    }
    // Debug: run the full audio engine for ~1.5s and report the play position.
    if let Some(path) = &args.selftest {
        do_selftest(path);
        return;
    }

    // A true first run = no config file written yet. Only then do we queue the
    // bundled demo track; once the user has run the app (config saved on exit),
    // we never auto-load it again, even if they later clear the playlist.
    let first_run = !config::Config::path().exists();
    let config = config::Config::load();

    // Skin: CLI arg > saved config > default.
    let skin_path = args
        .skin
        .clone()
        .or_else(|| config.skin.as_ref().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from(DEFAULT_SKIN));
    let skin = match Skin::load(&skin_path) {
        Ok(s) => {
            tracing::info!(path = %skin_path.display(), sheets = s.bitmaps.len(), "skin loaded");
            s
        }
        Err(e) => {
            tracing::error!(path = %skin_path.display(), error = %e, "failed to load skin");
            std::process::exit(1);
        }
    };

    // Debug: `wac --shot <out.png> [--press <button>] [skin]` renders one frame
    // headlessly to a PNG and exits — no window. Verifies compositing/press state
    // without a display.
    if let Some(path) = args.shot {
        save_screenshot(&skin, &path, args.press);
        return;
    }
    if let Some(path) = args.shot_eq {
        save_eq_screenshot(&skin, &path);
        return;
    }
    if let Some(path) = args.shot_pl {
        save_pl_screenshot(&skin, &path);
        return;
    }
    if let Some(path) = args.shot_prefs {
        save_prefs_screenshot(&skin, &path);
        return;
    }
    if let Some(path) = args.shot_settings {
        save_settings_screenshot(&skin, &path);
        return;
    }
    if let Some(path) = args.shot_shade {
        let textures: Vec<(&str, &[u8], u32, u32)> = skin
            .bitmaps
            .iter()
            .map(|(k, b)| (*k, b.rgba.as_slice(), b.width, b.height))
            .collect();
        let demo = main_window::Display {
            title: "wac - shade mode",
            title_color: [0.0, 1.0, 0.0, 1.0],
            marquee_px: 0.0,
            time_secs: 125,
            time_negative: false,
            state: main_window::PlayState::Playing,
            stereo: true,
            working: false,
            bitrate_kbps: 0,
            sample_rate_hz: 0,
            position: 0.4,
            has_track: true,
        };
        let rgba = render::capture_offscreen(
            CANVAS_W as u32,
            main_window::SHADE_H as u32,
            &textures,
            &main_window::shade_sprites(&demo),
        );
        image::save_buffer(
            &path,
            &rgba,
            CANVAS_W as u32,
            main_window::SHADE_H as u32,
            image::ColorType::Rgba8,
        )
        .expect("write png");
        tracing::info!(path = %path.display(), "wrote shade screenshot");
        return;
    }
    if let Some(path) = args.shot_eq_shade {
        let textures: Vec<(&str, &[u8], u32, u32)> = skin
            .bitmaps
            .iter()
            .map(|(k, b)| (*k, b.rgba.as_slice(), b.width, b.height))
            .collect();
        // Sample volume (0.7) + slightly left balance (-0.3) to show both thumbs.
        let rgba = render::capture_offscreen(
            CANVAS_W as u32,
            eq_window::SHADE_H as u32,
            &textures,
            &eq_window::shade_sprites(0.7, -0.3),
        );
        image::save_buffer(
            &path,
            &rgba,
            CANVAS_W as u32,
            eq_window::SHADE_H as u32,
            image::ColorType::Rgba8,
        )
        .expect("write png");
        tracing::info!(path = %path.display(), "wrote EQ shade screenshot");
        return;
    }

    // Open the audio output; continue without sound if it fails. The saved DSP
    // chain (order, enabled flags, parameters) is restored as the host is built.
    let dsp_init = config
        .dsp
        .iter()
        .map(|d| DspInit {
            name: d.name.clone(),
            enabled: d.enabled,
            params: d.params.clone(),
        })
        .collect();
    let engine = match AudioEngine::new(dsp_init) {
        Ok(e) => Some(e),
        Err(e) => {
            tracing::error!(error = %e, "audio init failed; continuing without sound");
            None
        }
    };

    // Apply persisted volume/EQ to the engine.
    if let Some(e) = &engine {
        e.set_volume(config.volume);
        e.set_balance(config.balance);
        e.set_replaygain_enabled(config.replaygain);
        e.set_eq_enabled(config.eq_enabled);
        e.set_eq_preamp(config.eq_preamp);
        for (i, &g) in config.eq_gains.iter().enumerate() {
            e.set_eq_band(i, g);
        }
    }

    // Playlist: CLI `--play` (auto-plays) takes precedence over the saved playlist.
    // Only the restored playlist resumes its last playback position.
    let (tracks, current, auto_play, position_secs) = if !args.play.is_empty() {
        let t = collect_tracks(&args.play);
        let cur = (!t.is_empty()).then_some(0);
        (t, cur, true, 0.0)
    } else if first_run {
        // First launch ever: queue the bundled demo (not auto-played) so there's
        // something to play right away.
        match find_demo() {
            Some(demo) => {
                tracing::info!(path = %demo.display(), "first run: queued bundled demo track");
                let t = collect_tracks(&[demo]);
                let cur = (!t.is_empty()).then_some(0);
                (t, cur, false, 0.0)
            }
            None => (Vec::new(), None, false, 0.0),
        }
    } else {
        let t = collect_tracks(&config.tracks.iter().map(PathBuf::from).collect::<Vec<_>>());
        let cur = config.current.filter(|&i| i < t.len());
        (t, cur, false, config.position_secs)
    };

    let event_loop = EventLoop::new().expect("create event loop");
    event_loop.set_control_flow(ControlFlow::Wait);

    let mut app = App::new(Startup {
        skin,
        skin_path,
        engine,
        tracks,
        current,
        auto_play,
        viz_mode: viz_mode_from_u8(config.viz_mode),
        shuffle: config.shuffle,
        repeat: config.repeat,
        balance: config.balance,
        eq_auto: config.eq_auto,
        pl_size: (config.pl_width, config.pl_height),
        double_size: config.double_size,
        always_on_top: config.always_on_top,
        show_eq: config.show_eq,
        show_pl: config.show_pl,
        show_prefs: config.show_prefs,
        show_settings: config.show_settings,
        main_pos: config.main_pos,
        eq_pos: config.eq_pos,
        pl_pos: config.pl_pos,
        prefs_pos: config.prefs_pos,
        settings_pos: config.settings_pos,
        position_secs,
    });
    event_loop.run_app(&mut app).expect("run event loop");

    app.save_config();
    tracing::info!("wac exiting");
}

/// Actions invokable from a context menu.
#[derive(Debug, Clone, Copy)]
enum MenuAction {
    Play,
    Pause,
    Stop,
    Next,
    Prev,
    AddFile,
    AddDir,
    RemoveSelected,
    CropToSelection,
    ClearPlaylist,
    SelectAll,
    SelectNone,
    InvertSelection,
    SortByTitle,
    FileInfo,
    NewList,
    SaveList,
    LoadList,
    ToggleEq,
    TogglePlaylist,
    TogglePrefs,
    ToggleSettings,
    NextSkin,
    Shade,
    Quit,
}

/// A secondary (toggleable) window.
#[derive(Debug, Clone, Copy)]
enum WinKind {
    Eq,
    Playlist,
    Prefs,
    Settings,
}

/// Cheap non-cryptographic randomness for shuffle (seeded by the clock).
fn pseudo_random() -> usize {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as usize)
        .unwrap_or(0)
}

/// Map a persisted visualizer-mode byte to a [`main_window::VizMode`].
fn viz_mode_from_u8(n: u8) -> main_window::VizMode {
    match n {
        1 => main_window::VizMode::Scope,
        2 => main_window::VizMode::Off,
        _ => main_window::VizMode::Spectrum,
    }
}

/// `--probe`: decode a file fully and report stats + display tags.
fn do_probe(path: &Path) {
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
fn do_selftest(path: &Path) {
    let engine = match AudioEngine::new(Vec::new()) {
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
        "selftest"
    );
}

/// Command-line arguments.
struct Args {
    /// Skin path, if given on the CLI (overrides the saved config).
    skin: Option<PathBuf>,
    /// `--play <mp3|dir>` (repeatable): tracks/directories for the playlist; the
    /// first track auto-plays on launch.
    play: Vec<PathBuf>,
    /// `--shot <png>`: render one main-window frame to a PNG and exit.
    shot: Option<PathBuf>,
    /// `--shot-eq <png>`: render one EQ-window frame to a PNG and exit.
    shot_eq: Option<PathBuf>,
    /// `--shot-pl <png>`: render one playlist-window frame to a PNG and exit.
    shot_pl: Option<PathBuf>,
    /// `--shot-prefs <png>`: render one prefs-window frame to a PNG and exit.
    shot_prefs: Option<PathBuf>,
    /// `--shot-settings <png>`: render the settings panel to a PNG and exit.
    shot_settings: Option<PathBuf>,
    /// `--shot-shade <png>`: render the shade-mode title bar to a PNG and exit.
    shot_shade: Option<PathBuf>,
    /// `--shot-eq-shade <png>`: render the EQ shade-mode bar to a PNG and exit.
    shot_eq_shade: Option<PathBuf>,
    /// `--press <button>`: which button to draw depressed in the shot.
    press: Option<Action>,
    /// `--probe <mp3>`: decode-only stats, then exit.
    probe: Option<PathBuf>,
    /// `--selftest <mp3>`: run the engine briefly, then exit.
    selftest: Option<PathBuf>,
}

impl Args {
    fn parse() -> Self {
        let raw: Vec<String> = std::env::args().skip(1).collect();
        let mut skin = None;
        let mut play = Vec::new();
        let mut shot = None;
        let mut shot_eq = None;
        let mut shot_pl = None;
        let mut shot_prefs = None;
        let mut shot_settings = None;
        let mut shot_shade = None;
        let mut shot_eq_shade = None;
        let mut press = None;
        let mut probe = None;
        let mut selftest = None;
        let mut i = 0;
        let take = |i: &mut usize| {
            let v = raw.get(*i + 1).map(PathBuf::from);
            *i += 2;
            v
        };
        while i < raw.len() {
            match raw[i].as_str() {
                "--play" => {
                    if let Some(p) = take(&mut i) {
                        play.push(p);
                    }
                }
                "--shot" => shot = take(&mut i),
                "--shot-eq" => shot_eq = take(&mut i),
                "--shot-pl" => shot_pl = take(&mut i),
                "--shot-prefs" => shot_prefs = take(&mut i),
                "--shot-settings" => shot_settings = take(&mut i),
                "--shot-shade" => shot_shade = take(&mut i),
                "--shot-eq-shade" => shot_eq_shade = take(&mut i),
                "--probe" => probe = take(&mut i),
                "--selftest" => selftest = take(&mut i),
                "--press" => {
                    press = raw.get(i + 1).and_then(|s| parse_action(s));
                    i += 2;
                }
                other => {
                    skin.get_or_insert_with(|| PathBuf::from(other));
                    i += 1;
                }
            }
        }
        Self {
            skin,
            play,
            shot,
            shot_eq,
            shot_pl,
            shot_prefs,
            shot_settings,
            shot_shade,
            shot_eq_shade,
            press,
            probe,
            selftest,
        }
    }
}

/// Map a button name to an [`Action`] (for `--press`).
fn parse_action(name: &str) -> Option<Action> {
    Some(match name.to_ascii_lowercase().as_str() {
        "previous" | "prev" => Action::Previous,
        "play" => Action::Play,
        "pause" => Action::Pause,
        "stop" => Action::Stop,
        "next" => Action::Next,
        "eject" => Action::Eject,
        "close" => Action::Close,
        "shuffle" => Action::Shuffle,
        "repeat" => Action::Repeat,
        "eq" => Action::EqToggle,
        "playlist" | "pl" => Action::PlToggle,
        _ => return None,
    })
}

/// Render the main window once headlessly and write it to `path` as a PNG.
fn save_screenshot(skin: &Skin, path: &std::path::Path, pressed: Option<Action>) {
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
    main_window::visualizer_sprites(
        &mut sprites,
        main_window::VizMode::Spectrum,
        &bars,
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
fn eq_graph_colors_f32(skin: &Skin) -> Vec<[f32; 4]> {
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

fn save_eq_screenshot(skin: &Skin, path: &std::path::Path) {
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
fn save_pl_screenshot(skin: &Skin, path: &std::path::Path) {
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
fn save_prefs_screenshot(skin: &Skin, path: &std::path::Path) {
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
fn save_settings_screenshot(skin: &Skin, path: &std::path::Path) {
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
        replaygain: false,
        shuffle: true,
        repeat: false,
        viz: "SPECTRUM",
        remaining: false,
        double_size: false,
        skin: "base-2.91",
    };
    let sprites = settings_window::frame_sprites(&ui);
    let (w, h) = (settings_window::W as u32, settings_window::H as u32);
    let rgba = render::capture_offscreen(w, h, &textures, &sprites);
    image::save_buffer(path, &rgba, w, h, image::ColorType::Rgba8).expect("write png");
    tracing::info!(path = %path.display(), "wrote settings screenshot");
}

/// One playlist entry.
struct Track {
    path: PathBuf,
    /// Display title: `"Artist - Title"` from the file's tags, falling back to
    /// the title tag alone, then the file name.
    title: String,
    /// Track length in seconds (from the file header), if known.
    duration: Option<f64>,
}

/// The playback queue and its selection/scroll state.
#[derive(Default)]
struct Playlist {
    tracks: Vec<Track>,
    /// Index of the currently-playing track.
    current: Option<usize>,
    /// Set of selected (highlighted) row indices.
    selected: std::collections::BTreeSet<usize>,
    /// Anchor row for shift-click range selection.
    anchor: Option<usize>,
    /// First visible row.
    scroll: usize,
}

impl Playlist {
    fn titles(&self) -> Vec<String> {
        self.tracks.iter().map(|t| t.title.clone()).collect()
    }

    /// Per-track durations in seconds (parallel to `tracks`).
    fn durations(&self) -> Vec<Option<f64>> {
        self.tracks.iter().map(|t| t.duration).collect()
    }

    /// Total running time of all tracks with a known duration, in seconds.
    fn total_secs(&self) -> f64 {
        self.tracks.iter().filter_map(|t| t.duration).sum()
    }

    /// Per-track selection flags (length = `tracks.len()`), for rendering.
    fn selection_flags(&self) -> Vec<bool> {
        (0..self.tracks.len())
            .map(|i| self.selected.contains(&i))
            .collect()
    }

    /// Replace the selection with just row `i` (plain click).
    fn select_only(&mut self, i: usize) {
        self.selected.clear();
        self.selected.insert(i);
        self.anchor = Some(i);
    }

    /// Toggle row `i` in the selection (ctrl-click).
    fn select_toggle(&mut self, i: usize) {
        if !self.selected.remove(&i) {
            self.selected.insert(i);
        }
        self.anchor = Some(i);
    }

    /// Select the range from the anchor to `i` inclusive (shift-click).
    fn select_range(&mut self, i: usize) {
        let a = self.anchor.unwrap_or(i);
        let (lo, hi) = (a.min(i), a.max(i));
        self.selected.clear();
        self.selected.extend(lo..=hi);
    }

    fn select_all(&mut self) {
        self.selected = (0..self.tracks.len()).collect();
    }

    fn select_none(&mut self) {
        self.selected.clear();
        self.anchor = None;
    }

    fn invert_selection(&mut self) {
        self.selected = (0..self.tracks.len())
            .filter(|i| !self.selected.contains(i))
            .collect();
    }

    /// Keep only rows where `keep[i]`, remapping current/selection/anchor/scroll.
    fn retain_by(&mut self, keep: &[bool]) {
        let mut new_index = vec![None; keep.len()];
        let mut n = 0;
        for (i, &k) in keep.iter().enumerate() {
            if k {
                new_index[i] = Some(n);
                n += 1;
            }
        }
        let mut idx = 0;
        self.tracks.retain(|_| {
            let k = keep[idx];
            idx += 1;
            k
        });
        self.current = self.current.and_then(|c| new_index[c]);
        self.selected = self.selected.iter().filter_map(|&i| new_index[i]).collect();
        self.anchor = self.anchor.and_then(|a| new_index[a]);
        let len = self.tracks.len();
        if len == 0 {
            self.scroll = 0;
        } else if self.scroll >= len {
            self.scroll = len - 1;
        }
    }

    /// Remove the selected rows.
    fn remove_selected(&mut self) {
        if self.selected.is_empty() {
            return;
        }
        let keep: Vec<bool> = (0..self.tracks.len())
            .map(|i| !self.selected.contains(&i))
            .collect();
        self.retain_by(&keep);
    }

    /// Crop to the selection (remove everything *not* selected).
    fn crop_to_selection(&mut self) {
        if self.selected.is_empty() {
            return;
        }
        let keep: Vec<bool> = (0..self.tracks.len())
            .map(|i| self.selected.contains(&i))
            .collect();
        self.retain_by(&keep);
    }

    fn clear(&mut self) {
        self.tracks.clear();
        self.current = None;
        self.selected.clear();
        self.anchor = None;
        self.scroll = 0;
    }

    /// Sort the tracks by a key derived from each track, keeping current/selection
    /// pointing at the same tracks.
    fn sort_by_key<K: Ord>(&mut self, key: impl Fn(&Track) -> K) {
        let mut order: Vec<usize> = (0..self.tracks.len()).collect();
        order.sort_by(|&a, &b| key(&self.tracks[a]).cmp(&key(&self.tracks[b])));
        // new_pos[old_index] = new_index.
        let mut new_pos = vec![0usize; order.len()];
        for (new_idx, &old_idx) in order.iter().enumerate() {
            new_pos[old_idx] = new_idx;
        }
        let mut taken: Vec<Option<Track>> = self.tracks.drain(..).map(Some).collect();
        self.tracks = order
            .iter()
            .map(|&old| taken[old].take().unwrap())
            .collect();
        self.current = self.current.map(|c| new_pos[c]);
        self.selected = self.selected.iter().map(|&i| new_pos[i]).collect();
        self.anchor = self.anchor.map(|a| new_pos[a]);
    }

    /// Scroll so that `i` is visible, given `rows` visible rows.
    fn ensure_visible(&mut self, i: usize, rows: usize) {
        if i < self.scroll {
            self.scroll = i;
        } else if rows > 0 && i >= self.scroll + rows {
            self.scroll = i + 1 - rows;
        }
    }
}

/// Convert a light-on-dark font BMP into a white alpha mask: glyph pixels become
/// white with alpha = luminance, the dark background becomes transparent. This
/// makes the font tintable to any color.
fn font_alpha_mask(rgba: &[u8]) -> Vec<u8> {
    let mut out = rgba.to_vec();
    for px in out.chunks_exact_mut(4) {
        let lum = px[0].max(px[1]).max(px[2]);
        px[0] = 255;
        px[1] = 255;
        px[2] = 255;
        px[3] = lum;
    }
    out
}

/// Audio file extensions we attempt to decode (covers the symphonia codecs and
/// containers enabled in the `audio` crate). Used to filter directory scans.
const AUDIO_EXTS: &[&str] = &[
    "mp3", "m4a", "m4b", "aac", "flac", "ogg", "oga", "wav", "wave", "aiff", "aif", "aifc", "caf",
    "mka", "mp1", "mp2", "mpa",
];

/// Whether `path` has a known audio extension (case-insensitive).
fn is_audio_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| AUDIO_EXTS.iter().any(|x| e.eq_ignore_ascii_case(x)))
}

/// Turn a track path into a [`Track`], reading tags + duration from its header.
fn track_from(path: PathBuf) -> Track {
    let meta = audio::read_meta(&path);
    let duration = meta.duration;
    // Prefer tags ("Artist - Title"), then the title tag, then the file name.
    let title = match (meta.artist, meta.title) {
        (Some(a), Some(t)) => format!("{a} - {t}"),
        (_, Some(t)) => t,
        _ => path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("?")
            .to_string(),
    };
    Track {
        path,
        title,
        duration,
    }
}

/// Locate the bundled `demo.mp3`: next to the executable (the packaged layout),
/// else `assets/demo.mp3` relative to the working dir (for `cargo run`).
fn find_demo() -> Option<PathBuf> {
    if let Some(dir) = std::env::current_exe().ok().and_then(|e| e.parent().map(Path::to_path_buf)) {
        let exe_demo = dir.join("demo.mp3");
        if exe_demo.is_file() {
            return Some(exe_demo);
        }
    }
    let dev_demo = PathBuf::from("assets/demo.mp3");
    dev_demo.is_file().then_some(dev_demo)
}

/// Expand `--play` paths into tracks: files are added directly; directories
/// contribute their audio files (recursively, sorted).
fn collect_tracks(paths: &[PathBuf]) -> Vec<Track> {
    let mut out = Vec::new();
    for p in paths {
        if p.is_dir() {
            let mut files = Vec::new();
            collect_audio_recursive(p, &mut files);
            files.sort();
            out.extend(files.into_iter().map(track_from));
        } else {
            out.push(track_from(p.clone()));
        }
    }
    out
}

/// Walk `dir` depth-first, appending audio files. Skips symlinks to avoid cycles.
fn collect_audio_recursive(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        let Ok(ft) = entry.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        if ft.is_dir() {
            collect_audio_recursive(&path, out);
        } else if is_audio_path(&path) {
            out.push(path);
        }
    }
}

/// All `.wsz` skins in the same directory as `current` (sorted), for hot-swap.
fn discover_skins(current: &Path) -> Vec<PathBuf> {
    let dir = current.parent().unwrap_or_else(|| Path::new("."));
    let mut skins: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|e| e.eq_ignore_ascii_case("wsz")))
        .collect();
    skins.sort();
    skins
}

/// Upload a skin's BMPs into a renderer. The bitmap font goes in as a white
/// alpha mask so text can be tinted; everything else is uploaded as-is.
fn upload_skin_textures(renderer: &mut render::Renderer, skin: &Skin) {
    for (file, bmp) in &skin.bitmaps {
        if *file == skin::font::SHEET {
            renderer.upload_texture(file, &font_alpha_mask(&bmp.rgba), bmp.width, bmp.height);
        } else {
            renderer.upload_texture(file, &bmp.rgba, bmp.width, bmp.height);
        }
    }
}

/// Whether we're running on a Wayland session. Only meaningful on Linux/BSD —
/// macOS and Windows never use Wayland. winit selects the Wayland backend when
/// `WAYLAND_DISPLAY` is set, and that backend forbids both client-set window
/// positions and always-on-top (they're compositor-owned).
fn is_wayland() -> bool {
    cfg!(all(unix, not(target_os = "macos"))) && std::env::var_os("WAYLAND_DISPLAY").is_some()
}

/// Whether the platform allows an app to set absolute window positions. Windows,
/// macOS and Linux/X11 do; **Wayland forbids it**, so there we don't try to save
/// or restore them.
fn positioning_supported() -> bool {
    !is_wayland()
}

/// How close (physical px) a companion must sit to the main window's edge to be
/// considered docked to it (and so move along when the main window is dragged).
const DOCK_TOLERANCE: i32 = 2;

/// A [`View`]'s on-screen rectangle in physical pixels, or `None` if the
/// platform doesn't report the position (Wayland).
fn view_rect(v: &View) -> Option<dock::Rect> {
    let p = v.window.outer_position().ok()?;
    let s = v.window.outer_size();
    Some(dock::Rect::new(p.x, p.y, s.width as i32, s.height as i32))
}

/// First-run window layout (logical pixels): Winamp stacks the main window, then
/// the EQ directly below it, then the playlist below the EQ. Used only when there
/// is no saved position yet and the platform allows positioning.
const FIRST_RUN_MAIN_POS: (i32, i32) = (120, 80);
const FIRST_RUN_EQ_POS: (i32, i32) = (120, 80 + CANVAS_H as i32);
const FIRST_RUN_PL_POS: (i32, i32) = (120, 80 + 2 * CANVAS_H as i32);

/// One on-screen window: its winit handle, wgpu renderer, scale, and cursor.
struct View {
    window: Arc<Window>,
    renderer: render::Renderer,
    /// DPI scale factor, to map physical cursor coords to canvas space.
    scale: f64,
    /// User-chosen window magnification (1.0 normal, 2.0 "double size"). Folds
    /// into the physical→canvas mapping alongside `scale`.
    ui_scale: f64,
    /// `Some((w, h))` unscaled minimum if the window is user-resizable; `None`
    /// for fixed windows (which winit pins via matching min/max constraints).
    min_size: Option<(f32, f32)>,
    /// Set while a forced resize is in flight: drop the temporary `max` pin once
    /// the matching `Resized` event lands, so a later drag has no min==max pair.
    unpin_pending: bool,
    /// Last cursor position in canvas (skin) coordinates.
    cursor: (f32, f32),
    /// Cleared until the window's first frame is painted. The window is created
    /// hidden and revealed on first paint so it never flashes blank/white before
    /// the skin is composited.
    shown: bool,
}

impl View {
    /// Create a frameless, transparent 275×116 window with its own renderer,
    /// preloaded with the skin's textures.
    fn new(event_loop: &ActiveEventLoop, skin: &Skin, title: &str, ui_scale: f64) -> Self {
        Self::sized(event_loop, skin, title, CANVAS_W, CANVAS_H, None, ui_scale)
    }

    /// Like [`View::new`] but with an explicit canvas size and an optional minimum
    /// size (which, when set, makes the window resizable). `ui_scale` magnifies
    /// the on-screen window; sprites stay at canvas (skin-pixel) coordinates and
    /// the GPU stretches them to fill.
    fn sized(
        event_loop: &ActiveEventLoop,
        skin: &Skin,
        title: &str,
        cw: f32,
        ch: f32,
        min: Option<(f32, f32)>,
        ui_scale: f64,
    ) -> Self {
        let mut attrs = Window::default_attributes()
            .with_title(title)
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(min.is_some())
            // Start hidden; revealed on the first paint (see `View::render`) so the
            // window appears already skinned instead of flashing blank/white.
            .with_visible(false)
            .with_inner_size(LogicalSize::new(cw as f64 * ui_scale, ch as f64 * ui_scale));
        if let Some((mw, mh)) = min {
            attrs =
                attrs.with_min_inner_size(LogicalSize::new(mw as f64 * ui_scale, mh as f64 * ui_scale));
        }
        let window = Arc::new(event_loop.create_window(attrs).expect("create window"));
        let scale = window.scale_factor();
        let size = window.inner_size();
        let mut renderer = render::Renderer::new(window.clone(), size.width, size.height, cw, ch);
        upload_skin_textures(&mut renderer, skin);
        window.request_redraw();
        Self {
            window,
            renderer,
            scale,
            ui_scale,
            min_size: min,
            unpin_pending: false,
            cursor: (0.0, 0.0),
            shown: false,
        }
    }

    /// Paint a frame and, on the first paint, reveal the (initially hidden)
    /// window so it never flashes blank before the skin is composited. A redraw
    /// is requested after reveal so backends that drop presents to a hidden
    /// surface still repaint once the window is mapped.
    fn render(&mut self, sprites: &[render::Sprite]) {
        self.renderer.render(sprites);
        if !self.shown {
            self.shown = true;
            self.window.set_visible(true);
            self.window.request_redraw();
        }
    }

    /// Reconfigure the surface for an OS resize, and once a forced magnification
    /// resize has landed, drop the temporary `max` pin (see `forced_resize`).
    fn resized(&mut self, width: u32, height: u32) {
        self.renderer.resize(width, height);
        if std::mem::take(&mut self.unpin_pending) {
            self.window.set_max_inner_size(None::<LogicalSize<f64>>);
        }
    }

    /// Resize a fixed (non-resizable) window to `req`. winit pins such a window
    /// via matching min==max, so `request_inner_size` alone is clamped away —
    /// set min==max to force the new size (this also forces shrinking), then drop
    /// the `max` again once it lands so a later `drag_window` has no equal
    /// constraint pair to renegotiate (which made the window flicker mid-drag).
    fn forced_resize(&mut self, req: LogicalSize<f64>) {
        self.window.set_min_inner_size(Some(req));
        self.window.set_max_inner_size(Some(req));
        if let Some(new) = self.window.request_inner_size(req) {
            // Synchronous resize: it has already landed, so unpin now.
            self.renderer.resize(new.width, new.height);
            self.window.set_max_inner_size(None::<LogicalSize<f64>>);
        } else {
            // Async: unpin when the `Resized` event arrives (see `resized`).
            self.unpin_pending = true;
        }
        self.window.request_redraw();
    }

    fn set_cursor(&mut self, pos: PhysicalPosition<f64>) {
        let f = self.scale * self.ui_scale;
        self.cursor = ((pos.x / f) as f32, (pos.y / f) as f32);
    }

    /// Re-magnify the window to `ui_scale`× its current canvas size. The `Resized`
    /// event that follows reconfigures the surface; the canvas is unchanged so
    /// sprites simply stretch.
    fn apply_ui_scale(&mut self, ui_scale: f64) {
        self.ui_scale = ui_scale;
        let (cw, ch) = self.renderer.canvas();
        let req = LogicalSize::new(cw as f64 * ui_scale, ch as f64 * ui_scale);
        match self.min_size {
            // Fixed windows: force the size, then unpin (see `forced_resize`).
            None => self.forced_resize(req),
            // The resizable playlist isn't pinned, so just rescale its minimum
            // floor and request the new size.
            Some((mw, mh)) => {
                let min = LogicalSize::new(mw as f64 * ui_scale, mh as f64 * ui_scale);
                self.window.set_min_inner_size(Some(min));
                if let Some(new) = self.window.request_inner_size(req) {
                    self.renderer.resize(new.width, new.height);
                }
                self.window.request_redraw();
            }
        }
    }

    fn request_redraw(&self) {
        self.window.request_redraw();
    }

    /// Restore a saved absolute position (physical pixels). No-op where the
    /// platform forbids positioning (Wayland).
    fn restore_position(&self, pos: [i32; 2]) {
        if positioning_supported() {
            self.window
                .set_outer_position(PhysicalPosition::new(pos[0], pos[1]));
        }
    }

    /// Apply a first-run default position (logical pixels, DPI-scaled by winit).
    fn place_default(&self, x: i32, y: i32) {
        if positioning_supported() {
            self.window.set_outer_position(LogicalPosition::new(x, y));
        }
    }

    /// Current outer position in physical pixels, for persistence. `None` if the
    /// platform doesn't report it (Wayland).
    fn position(&self) -> Option<[i32; 2]> {
        self.window.outer_position().ok().map(|p| [p.x, p.y])
    }
}

/// Initial state handed to [`App::new`] (from CLI + saved config).
struct Startup {
    skin: Skin,
    skin_path: PathBuf,
    engine: Option<AudioEngine>,
    tracks: Vec<Track>,
    current: Option<usize>,
    auto_play: bool,
    viz_mode: main_window::VizMode,
    shuffle: bool,
    repeat: bool,
    balance: f32,
    eq_auto: bool,
    pl_size: (f32, f32),
    double_size: bool,
    always_on_top: bool,
    /// Which secondary windows to open at launch (restored from config).
    show_eq: bool,
    show_pl: bool,
    show_prefs: bool,
    show_settings: bool,
    /// Saved per-window outer positions (physical px), restored where supported.
    main_pos: Option<[i32; 2]>,
    eq_pos: Option<[i32; 2]>,
    pl_pos: Option<[i32; 2]>,
    prefs_pos: Option<[i32; 2]>,
    settings_pos: Option<[i32; 2]>,
    /// Position (seconds) to resume the restored track at.
    position_secs: f64,
}

struct App {
    skin: Skin,
    /// Path the current skin was loaded from (for saving + hot-swap).
    skin_path: PathBuf,
    /// Skins discovered next to the current one, for hot-swap cycling.
    skin_paths: Vec<PathBuf>,
    /// Audio output (None if the device couldn't be opened).
    engine: Option<AudioEngine>,
    /// The playback queue.
    playlist: Playlist,
    main: Option<View>,
    eq: Option<View>,
    pl: Option<View>,
    prefs: Option<View>,
    settings: Option<View>,
    /// Main window: what the mouse is grabbing (button press or slider drag).
    main_grab: Option<Hit>,
    /// Position fraction while dragging the main position bar.
    main_scrub: f32,
    /// EQ window: slider/button currently grabbed.
    eq_grab: Option<eq_window::Hit>,
    /// EQ presets dropdown (preset index), if open.
    eq_menu: Option<menu::Menu<usize>>,
    /// Playlist window: row/control currently grabbed.
    pl_grab: Option<playlist_window::Hit>,
    /// Prefs window: row/control currently grabbed, and the selected plugin row.
    prefs_grab: Option<prefs_window::Hit>,
    prefs_selected: Option<usize>,
    /// First visible row of the (scrollable) prefs plugin list.
    prefs_scroll: usize,
    /// A held parameter stepper `(param index, direction, next-repeat time)`
    /// for auto-repeat. `None` when no stepper is held.
    prefs_param_held: Option<(usize, f32, Instant)>,
    /// Last row click (index, time) for double-click detection.
    last_click: Option<(usize, Instant)>,
    /// Latches `engine.is_finished()` so a track only auto-advances once.
    was_finished: bool,
    /// Track index queued in the engine for gapless playback (the next track).
    enqueued: Option<usize>,
    /// Last-seen engine gapless advance counter (to sync `current` on transition).
    last_advance: u64,
    /// Visualizer display mode.
    viz_mode: main_window::VizMode,
    /// FFT spectrum analyzer.
    analyzer: audio::Analyzer,
    /// Song-title marquee scroll offset (pixels).
    marquee_px: f32,
    /// While dragging the title: `(cursor_x_at_grab, marquee_px_at_grab)`.
    marquee_grab: Option<(f32, f32)>,
    /// Whether the main window is collapsed to shade mode.
    shaded: bool,
    /// Whether the EQ / playlist windows are collapsed to shade mode.
    eq_shaded: bool,
    pl_shaded: bool,
    /// Last titlebar click `(window, time)`, for double-click-to-shade detection.
    last_title_click: Option<(WindowId, Instant)>,
    /// Shuffle / repeat playback toggles.
    shuffle: bool,
    repeat: bool,
    /// Stereo balance in [-1, 1] (0 = centered). Applied to the engine as pan.
    balance: f32,
    /// Auto-load a per-track EQ preset (clutter `AUTO`).
    eq_auto: bool,
    /// Time display shows remaining (countdown) instead of elapsed.
    show_remaining: bool,
    /// Active "jump to file" incremental search query (`Some` = jump mode).
    jump_query: Option<String>,
    /// Main-window options menu (text menu), if open.
    menu: Option<menu::Menu<MenuAction>>,
    /// Playlist flyout menu: which button is open and the hovered sub-item.
    pl_menu: Option<playlist_window::PlButton>,
    pl_menu_hover: Option<usize>,
    /// Current keyboard modifiers (for ctrl/shift-click selection in the playlist).
    modifiers: ModifiersState,
    /// Playlist window size in skin pixels (≥ MIN_W × MIN_H).
    pl_size: (f32, f32),
    /// "Double size" mode: render every window at 2× (Winamp's Ctrl+D).
    double_size: bool,
    /// Keep windows above others (clutter-bar `A`).
    always_on_top: bool,
    /// Desired initial visibility of the secondary windows (from config),
    /// consumed once by [`App::resumed`] when the windows are first created.
    init_show_eq: bool,
    init_show_pl: bool,
    init_show_prefs: bool,
    init_show_settings: bool,
    /// Saved per-window positions, consumed once by [`App::resumed`].
    init_main_pos: Option<[i32; 2]>,
    init_eq_pos: Option<[i32; 2]>,
    init_pl_pos: Option<[i32; 2]>,
    init_prefs_pos: Option<[i32; 2]>,
    init_settings_pos: Option<[i32; 2]>,
    /// Last seen main-window position (physical px), to move docked companions
    /// with it. `None` until the first `Moved`. Docking only runs where the
    /// platform allows positioning (not Wayland).
    last_main_pos: Option<[i32; 2]>,
}

impl App {
    fn new(s: Startup) -> Self {
        let mut playlist = Playlist {
            tracks: s.tracks,
            ..Playlist::default()
        };
        // Restore/select the current track; auto-play only when asked (CLI --play).
        if let Some(i) = s.current.filter(|&i| i < playlist.tracks.len()) {
            playlist.current = Some(i);
            playlist.select_only(i);
            playlist.ensure_visible(i, playlist_window::visible_rows(s.pl_size.1));
            if let Some(e) = &s.engine {
                e.load(&playlist.tracks[i].path);
                // Resume where we left off (the Seek lands after Load in the
                // decode thread's queue, so it cues the position even paused).
                if s.position_secs > 0.0 {
                    e.seek(s.position_secs);
                }
                if s.auto_play {
                    e.play();
                }
            }
        }
        let skin_paths = discover_skins(&s.skin_path);
        Self {
            skin: s.skin,
            skin_path: s.skin_path,
            skin_paths,
            engine: s.engine,
            playlist,
            main: None,
            eq: None,
            pl: None,
            prefs: None,
            settings: None,
            main_grab: None,
            main_scrub: 0.0,
            eq_grab: None,
            eq_menu: None,
            pl_grab: None,
            prefs_grab: None,
            prefs_selected: None,
            prefs_scroll: 0,
            prefs_param_held: None,
            last_click: None,
            was_finished: false,
            enqueued: None,
            last_advance: 0,
            viz_mode: s.viz_mode,
            analyzer: audio::Analyzer::new(),
            marquee_px: 0.0,
            marquee_grab: None,
            shaded: false,
            eq_shaded: false,
            pl_shaded: false,
            last_title_click: None,
            shuffle: s.shuffle,
            repeat: s.repeat,
            balance: s.balance,
            eq_auto: s.eq_auto,
            show_remaining: false,
            jump_query: None,
            menu: None,
            pl_menu: None,
            pl_menu_hover: None,
            modifiers: ModifiersState::empty(),
            pl_size: (
                s.pl_size.0.max(playlist_window::MIN_W),
                s.pl_size.1.max(playlist_window::MIN_H),
            ),
            double_size: s.double_size,
            always_on_top: s.always_on_top,
            init_show_eq: s.show_eq,
            init_show_pl: s.show_pl,
            init_show_prefs: s.show_prefs,
            init_show_settings: s.show_settings,
            init_main_pos: s.main_pos,
            init_eq_pos: s.eq_pos,
            init_pl_pos: s.pl_pos,
            init_prefs_pos: s.prefs_pos,
            init_settings_pos: s.settings_pos,
            last_main_pos: None,
        }
    }

    /// Current window magnification factor (2× in double-size mode, else 1×).
    fn ui_scale(&self) -> f64 {
        if self.double_size { 2.0 } else { 1.0 }
    }

    /// Toggle double-size mode and re-magnify every open window.
    fn toggle_double_size(&mut self) {
        self.double_size = !self.double_size;
        let f = self.ui_scale();
        for v in [
            self.main.as_mut(),
            self.eq.as_mut(),
            self.pl.as_mut(),
            self.prefs.as_mut(),
            self.settings.as_mut(),
        ]
        .into_iter()
        .flatten()
        {
            v.apply_ui_scale(f);
        }
    }

    /// Whether a titlebar press on window `id` completes a double-click (and
    /// records the press otherwise). Used for double-click-to-shade.
    fn is_double_title_click(&mut self, id: WindowId) -> bool {
        let now = Instant::now();
        let dbl = matches!(self.last_title_click, Some((wid, t))
            if wid == id && now.duration_since(t) < DOUBLE_CLICK);
        self.last_title_click = if dbl { None } else { Some((id, now)) };
        dbl
    }

    /// Apply (or clear) the main window's region-shape mask from the skin's
    /// `normal` polygon. Skins without a region stay rectangular. No-op while
    /// shaded (the shade bar is rectangular).
    fn apply_main_region_mask(&mut self) {
        let mask = self
            .skin
            .region
            .coverage_mask("normal", CANVAS_W as u32, CANVAS_H as u32);
        if let Some(v) = self.main.as_mut() {
            match &mask {
                Some(m) => v
                    .renderer
                    .set_region_mask(Some((m, CANVAS_W as u32, CANVAS_H as u32))),
                None => v.renderer.set_region_mask(None),
            }
        }
    }

    /// Toggle the main window between full and shade (collapsed) mode.
    fn toggle_shade(&mut self) {
        self.shaded = !self.shaded;
        let h = if self.shaded {
            main_window::SHADE_H
        } else {
            CANVAS_H
        };
        if let Some(v) = self.main.as_mut() {
            v.renderer.set_canvas(CANVAS_W, h);
            let req = LogicalSize::new(CANVAS_W as f64 * v.ui_scale, h as f64 * v.ui_scale);
            v.forced_resize(req);
            if self.shaded {
                // The shade bar is rectangular — drop the region shape.
                v.renderer.set_region_mask(None);
            }
        }
        if !self.shaded {
            self.apply_main_region_mask();
        }
    }

    /// Persist the current state to the config file.
    fn save_config(&self) {
        let (volume, eq_enabled, eq_preamp, eq_gains) = match &self.engine {
            Some(e) => (
                e.volume(),
                e.eq_enabled(),
                e.eq_preamp(),
                (0..audio::EQ_BANDS).map(|i| e.eq_band(i)).collect(),
            ),
            None => (1.0, false, 0.0, vec![0.0; audio::EQ_BANDS]),
        };
        let viz_mode = match self.viz_mode {
            main_window::VizMode::Spectrum => 0,
            main_window::VizMode::Scope => 1,
            main_window::VizMode::Off => 2,
        };
        config::Config {
            volume,
            balance: self.balance,
            eq_enabled,
            eq_auto: self.eq_auto,
            eq_preamp,
            eq_gains,
            replaygain: self
                .engine
                .as_ref()
                .is_some_and(AudioEngine::replaygain_enabled),
            viz_mode,
            shuffle: self.shuffle,
            repeat: self.repeat,
            pl_width: self.pl_size.0,
            pl_height: self.pl_size.1,
            double_size: self.double_size,
            always_on_top: self.always_on_top,
            show_eq: self.eq.is_some(),
            show_pl: self.pl.is_some(),
            show_prefs: self.prefs.is_some(),
            show_settings: self.settings.is_some(),
            // Save outer positions where the platform reports them (Wayland won't,
            // so those stay None and are simply not restored).
            main_pos: self.main.as_ref().and_then(View::position),
            eq_pos: self.eq.as_ref().and_then(View::position),
            pl_pos: self.pl.as_ref().and_then(View::position),
            prefs_pos: self.prefs.as_ref().and_then(View::position),
            settings_pos: self.settings.as_ref().and_then(View::position),
            dsp: self.dsp_state(),
            skin: Some(self.skin_path.display().to_string()),
            tracks: self
                .playlist
                .tracks
                .iter()
                .map(|t| t.path.display().to_string())
                .collect(),
            current: self.playlist.current,
            // Where playback stopped, so the next launch resumes the track.
            position_secs: self.engine.as_ref().map_or(0.0, AudioEngine::position_secs),
        }
        .save();
    }

    /// Snapshot the DSP chain (name, enabled, parameter values) in chain order,
    /// for persistence.
    fn dsp_state(&self) -> Vec<config::DspPluginState> {
        let Some(engine) = &self.engine else {
            return Vec::new();
        };
        engine
            .dsp_plugins()
            .into_iter()
            .enumerate()
            .map(|(i, (name, enabled))| config::DspPluginState {
                name,
                enabled,
                params: engine.dsp_params(i).iter().map(|p| p.value).collect(),
            })
            .collect()
    }

    /// Hot-swap to a different skin: reload it and re-upload textures everywhere.
    fn load_skin(&mut self, path: PathBuf) {
        let skin = match Skin::load(&path) {
            Ok(s) => s,
            Err(e) => {
                tracing::error!(path = %path.display(), error = %e, "skin load failed");
                return;
            }
        };
        for v in [
            &mut self.main,
            &mut self.eq,
            &mut self.pl,
            &mut self.prefs,
            &mut self.settings,
        ]
        .into_iter()
        .flatten()
        {
            upload_skin_textures(&mut v.renderer, &skin);
            v.window.request_redraw();
        }
        tracing::info!(path = %path.display(), "skin hot-swapped");
        self.skin = skin;
        self.skin_path = path;
        // Re-shape the main window for the new skin (unless collapsed to shade).
        if !self.shaded {
            self.apply_main_region_mask();
        }
    }

    /// Cycle to the next discovered skin (hot-swap).
    fn cycle_skin(&mut self) {
        if self.skin_paths.is_empty() {
            return;
        }
        let idx = self
            .skin_paths
            .iter()
            .position(|p| *p == self.skin_path)
            .unwrap_or(0);
        let next = self.skin_paths[(idx + 1) % self.skin_paths.len()].clone();
        self.load_skin(next);
    }

    // --- main-window options menu (text menu) ---

    /// Open the main options menu at `(x, y)`.
    fn open_menu(&mut self, x: f32, y: f32) {
        let it = |label, action, enabled| menu::Item {
            label,
            action,
            enabled,
        };
        let has = !self.playlist.tracks.is_empty();
        let items = vec![
            it("Play", MenuAction::Play, true),
            it("Pause", MenuAction::Pause, true),
            it("Stop", MenuAction::Stop, true),
            it("Previous", MenuAction::Prev, has),
            it("Next", MenuAction::Next, has),
            it("Equalizer", MenuAction::ToggleEq, true),
            it("Playlist", MenuAction::TogglePlaylist, true),
            it("DSP Plugins", MenuAction::TogglePrefs, true),
            it("Settings", MenuAction::ToggleSettings, true),
            it(
                "Next Skin",
                MenuAction::NextSkin,
                !self.skin_paths.is_empty(),
            ),
            it("Toggle Shade", MenuAction::Shade, true),
            it("Quit", MenuAction::Quit, true),
        ];
        self.menu = Some(menu::Menu::new(x, y, items, (CANVAS_W, CANVAS_H)));
    }

    /// Handle a click on playlist flyout item `i` of menu button `b`.
    fn playlist_flyout(
        &mut self,
        b: playlist_window::PlButton,
        i: usize,
        event_loop: &ActiveEventLoop,
    ) {
        use playlist_window::PlButton as B;
        // Flyout item order (0 = topmost) matches `flyout_sprite` in playlist_window.
        let action = match (b, i) {
            (B::Add, 0) => return, // Add URL: not supported (local files only)
            (B::Add, 1) => MenuAction::AddDir,
            (B::Add, _) => MenuAction::AddFile,
            (B::Remove, 0) => MenuAction::ClearPlaylist,
            (B::Remove, 1) => MenuAction::CropToSelection,
            (B::Remove, _) => MenuAction::RemoveSelected,
            (B::Select, 0) => MenuAction::InvertSelection,
            (B::Select, 1) => MenuAction::SelectNone,
            (B::Select, _) => MenuAction::SelectAll,
            (B::Misc, 0) => MenuAction::SortByTitle,
            (B::Misc, 1) => MenuAction::FileInfo,
            (B::Misc, _) => return, // misc options: nothing yet
            (B::List, 0) => MenuAction::NewList,
            (B::List, 1) => MenuAction::SaveList,
            (B::List, _) => MenuAction::LoadList,
        };
        self.invoke(action, event_loop);
    }

    /// Invoke a menu action.
    fn invoke(&mut self, action: MenuAction, event_loop: &ActiveEventLoop) {
        match action {
            MenuAction::Play => self.activate(Action::Play, event_loop),
            MenuAction::Pause => self.activate(Action::Pause, event_loop),
            MenuAction::Stop => self.activate(Action::Stop, event_loop),
            MenuAction::Next => self.activate(Action::Next, event_loop),
            MenuAction::Prev => self.activate(Action::Previous, event_loop),
            MenuAction::AddFile => {
                // Use the multi-file picker (`pick_files`): the single-file
                // `pick_file` doesn't open under some xdg-portal versions, while
                // the plural variant (also used by Eject) does — and multi-select
                // matches Winamp's "Add file(s)".
                if let Some(files) = rfd::FileDialog::new()
                    .add_filter("Audio files", AUDIO_EXTS)
                    .pick_files()
                {
                    self.playlist
                        .tracks
                        .extend(files.into_iter().map(track_from));
                }
            }
            MenuAction::AddDir => {
                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                    self.playlist.tracks.extend(collect_tracks(&[d]));
                }
            }
            MenuAction::RemoveSelected => self.playlist.remove_selected(),
            MenuAction::CropToSelection => self.playlist.crop_to_selection(),
            MenuAction::ClearPlaylist => {
                self.playlist.clear();
                if let Some(e) = &self.engine {
                    e.stop();
                }
            }
            MenuAction::SelectAll => self.playlist.select_all(),
            MenuAction::SelectNone => self.playlist.select_none(),
            MenuAction::InvertSelection => self.playlist.invert_selection(),
            MenuAction::SortByTitle => self.playlist.sort_by_key(|t| t.title.to_lowercase()),
            MenuAction::FileInfo => {
                for &i in &self.playlist.selected {
                    if let Some(t) = self.playlist.tracks.get(i) {
                        tracing::info!(index = i, title = %t.title, path = %t.path.display(), "file info");
                    }
                }
            }
            MenuAction::NewList => {
                self.playlist.clear();
                if let Some(e) = &self.engine {
                    e.stop();
                }
            }
            MenuAction::SaveList => self.save_playlist(),
            MenuAction::LoadList => self.load_playlist(),
            MenuAction::ToggleEq => self.toggle_window(event_loop, WinKind::Eq),
            MenuAction::TogglePlaylist => self.toggle_window(event_loop, WinKind::Playlist),
            MenuAction::TogglePrefs => self.toggle_window(event_loop, WinKind::Prefs),
            MenuAction::ToggleSettings => self.toggle_window(event_loop, WinKind::Settings),
            MenuAction::NextSkin => self.cycle_skin(),
            MenuAction::Shade => self.toggle_shade(),
            MenuAction::Quit => event_loop.exit(),
        }
        // Repaint windows whose state may have changed.
        for v in [&self.main, &self.eq, &self.pl, &self.prefs, &self.settings]
            .into_iter()
            .flatten()
        {
            v.request_redraw();
        }
    }

    /// Show/hide a secondary window (recreating it if it was closed).
    fn toggle_window(&mut self, event_loop: &ActiveEventLoop, kind: WinKind) {
        // The playlist is resizable, so it gets its own constructor.
        if matches!(kind, WinKind::Playlist) {
            self.pl = match self.pl {
                Some(_) => None,
                None => Some(self.new_pl_view(event_loop)),
            };
            // Paint the first frame so the (hidden) window reveals already skinned.
            if let Some(v) = &self.pl {
                v.window.set_window_level(self.window_level());
                self.redraw_pl();
            }
            return;
        }
        // The settings panel is a plain (non-skinned) fixed-size window.
        if matches!(kind, WinKind::Settings) {
            self.settings = match self.settings {
                Some(_) => None,
                None => Some(View::sized(
                    event_loop,
                    &self.skin,
                    "wac — settings",
                    settings_window::W,
                    settings_window::H,
                    None,
                    self.ui_scale(),
                )),
            };
            if let Some(v) = &self.settings {
                v.window.set_window_level(self.window_level());
                self.redraw_settings();
            }
            return;
        }
        // The DSP prefs window is self-drawn and taller than the skin canvas.
        if matches!(kind, WinKind::Prefs) {
            if self.prefs.is_some() {
                self.close_prefs();
            } else {
                self.prefs = Some(View::sized(
                    event_loop,
                    &self.skin,
                    "wac — dsp plugins",
                    prefs_window::W,
                    prefs_window::H,
                    None,
                    self.ui_scale(),
                ));
                if let Some(v) = &self.prefs {
                    v.window.set_window_level(self.window_level());
                }
                self.redraw_prefs();
            }
            return;
        }
        let ui_scale = self.ui_scale();
        let level = self.window_level();
        let (slot, title) = match kind {
            WinKind::Eq => (&mut self.eq, "wac — equalizer"),
            WinKind::Playlist | WinKind::Settings | WinKind::Prefs => unreachable!(),
        };
        if slot.is_some() {
            *slot = None;
        } else {
            let v = View::new(event_loop, &self.skin, title, ui_scale);
            v.window.set_window_level(level);
            *slot = Some(v);
            self.redraw_eq();
        }
    }

    /// Create the (resizable) playlist window at the persisted size.
    fn new_pl_view(&self, event_loop: &ActiveEventLoop) -> View {
        View::sized(
            event_loop,
            &self.skin,
            "wac — playlist",
            self.pl_size.0,
            self.pl_size.1,
            Some((playlist_window::MIN_W, playlist_window::MIN_H)),
            self.ui_scale(),
        )
    }

    /// Load and play track `i`, updating selection/scroll and repainting.
    fn play_index(&mut self, i: usize) {
        if i >= self.playlist.tracks.len() {
            return;
        }
        self.playlist.current = Some(i);
        self.playlist.select_only(i);
        self.playlist
            .ensure_visible(i, playlist_window::visible_rows(self.pl_size.1));
        if let Some(e) = &self.engine {
            e.load(&self.playlist.tracks[i].path);
            e.play();
        }
        // Pre-queue the following track for gapless playback.
        self.enqueue_next();
        if self.eq_auto {
            self.auto_apply_eq_preset(&self.playlist.tracks[i].path.clone());
        }
        if let Some(v) = &self.main {
            v.request_redraw();
        }
        if let Some(v) = &self.pl {
            v.request_redraw();
        }
    }

    /// Auto-load the EQ preset matching `path` when EQ `AUTO` is on.
    ///
    /// Placeholder: per-track auto-presets (matching a named/`.EQF` preset to the
    /// track or its folder, like Winamp's "Auto") are deferred. The hook is wired
    /// — `AUTO` toggles state and this runs on every track change — but the
    /// lookup/apply is intentionally left empty for now.
    fn auto_apply_eq_preset(&mut self, _path: &std::path::Path) {
        // TODO: resolve and apply a per-track EQ preset (deferred).
        tracing::debug!("eq auto-preset: deferred (no-op)");
    }

    /// Save the playlist to an `.m3u` file chosen via a save dialog (EXTM3U).
    fn save_playlist(&self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Playlist", &["m3u", "m3u8"])
            .set_file_name("playlist.m3u")
            .save_file()
        else {
            return;
        };
        let mut text = String::from("#EXTM3U\n");
        for t in &self.playlist.tracks {
            text.push_str(&format!("#EXTINF:-1,{}\n{}\n", t.title, t.path.display()));
        }
        if let Err(e) = std::fs::write(&path, text) {
            tracing::warn!(path = %path.display(), error = %e, "failed to save playlist");
        }
    }

    /// Replace the playlist with tracks loaded from an `.m3u` chosen via a dialog.
    fn load_playlist(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Playlist", &["m3u", "m3u8"])
            .pick_file()
        else {
            return;
        };
        let Ok(text) = std::fs::read_to_string(&path) else {
            tracing::warn!(path = %path.display(), "failed to read playlist");
            return;
        };
        let base = path.parent();
        let tracks: Vec<Track> = text
            .lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|l| {
                let p = PathBuf::from(l);
                // Resolve relative entries against the playlist's directory.
                let p = if p.is_absolute() {
                    p
                } else {
                    base.map_or_else(|| p.clone(), |b| b.join(&p))
                };
                track_from(p)
            })
            .collect();
        self.playlist.clear();
        self.playlist.tracks = tracks;
    }

    /// Advance to the next track when the current one ends, honoring shuffle and
    /// repeat, or stop at the end of the playlist.
    fn advance(&mut self) {
        match self.next_index() {
            Some(n) => self.play_index(n),
            None => {
                if let Some(e) = &self.engine {
                    e.pause(); // end of playlist
                }
            }
        }
    }

    /// The track that follows the current one, honoring shuffle and repeat, or
    /// `None` at the end of the playlist. Pure (no side effects) so it can drive
    /// both manual advance and gapless pre-queuing.
    fn next_index(&self) -> Option<usize> {
        let len = self.playlist.tracks.len();
        let c = self.playlist.current?;
        if self.shuffle && len > 1 {
            // Random track other than the current one.
            let mut r = pseudo_random() % len;
            if r == c {
                r = (r + 1) % len;
            }
            Some(r)
        } else if c + 1 < len {
            Some(c + 1)
        } else if self.repeat && len > 0 {
            Some(0) // wrap to the start
        } else {
            None
        }
    }

    /// Pre-queue the next track in the engine for gapless playback (or clear the
    /// queue at the end of the playlist).
    fn enqueue_next(&mut self) {
        let next = self.next_index();
        self.enqueued = next;
        if let Some(e) = &self.engine {
            let path = next
                .and_then(|i| self.playlist.tracks.get(i))
                .map(|t| t.path.clone());
            e.enqueue(path.as_deref());
        }
    }

    // --- main window ---

    /// Set the stereo balance (`[-1, 1]`, 0 = centered), apply it to the engine
    /// (panning the output), and keep it for persistence.
    fn set_balance(&mut self, b: f32) {
        self.balance = b.clamp(-1.0, 1.0);
        if let Some(e) = &self.engine {
            e.set_balance(self.balance);
        }
    }

    /// The winit window level for the current always-on-top state.
    fn window_level(&self) -> winit::window::WindowLevel {
        if self.always_on_top {
            winit::window::WindowLevel::AlwaysOnTop
        } else {
            winit::window::WindowLevel::Normal
        }
    }

    /// Apply the current always-on-top state to every open window.
    ///
    /// Platform support is winit's: **Windows** (`HWND_TOPMOST`), **macOS**
    /// (`NSWindow` level) and **Linux/X11** (`_NET_WM_STATE_ABOVE`) honor it;
    /// **Wayland** has no client-settable window level, so the call is a no-op
    /// there and the compositor has to pin the window instead — we log how.
    fn apply_always_on_top(&self) {
        let level = self.window_level();
        for v in [&self.main, &self.eq, &self.pl, &self.prefs, &self.settings]
            .into_iter()
            .flatten()
        {
            v.window.set_window_level(level);
        }
        if self.always_on_top && is_wayland() {
            tracing::warn!(
                "always-on-top isn't settable by apps on Wayland; pin wac via your \
                 compositor (Hyprland: focus the window + SUPER+P, or add \
                 `windowrulev2 = pin, title:^(wac.*)$`)"
            );
        }
    }

    /// Restore each window's saved position, or place the main/EQ/playlist trio
    /// in Winamp's stacked default on first run. No-op where the platform forbids
    /// positioning (Wayland). Called once from [`App::resumed`].
    fn restore_positions(&self) {
        if !positioning_supported() {
            return;
        }
        if let Some(v) = &self.main {
            match self.init_main_pos {
                Some(p) => v.restore_position(p),
                None => v.place_default(FIRST_RUN_MAIN_POS.0, FIRST_RUN_MAIN_POS.1),
            }
        }
        if let Some(v) = &self.eq {
            match self.init_eq_pos {
                Some(p) => v.restore_position(p),
                None => v.place_default(FIRST_RUN_EQ_POS.0, FIRST_RUN_EQ_POS.1),
            }
        }
        if let Some(v) = &self.pl {
            match self.init_pl_pos {
                Some(p) => v.restore_position(p),
                None => v.place_default(FIRST_RUN_PL_POS.0, FIRST_RUN_PL_POS.1),
            }
        }
        // The DSP and settings panels are hidden on first run, so they have no
        // stacked default — only restore an explicitly saved position.
        if let (Some(v), Some(p)) = (&self.prefs, self.init_prefs_pos) {
            v.restore_position(p);
        }
        if let (Some(v), Some(p)) = (&self.settings, self.init_settings_pos) {
            v.restore_position(p);
        }
    }

    /// Build the main window's render state from engine + grab.
    fn main_ui(&self) -> Ui {
        let (volume, mut position, has_track) = match &self.engine {
            Some(e) => {
                let dur = e.duration_secs();
                let pos = if dur > 0.0 {
                    (e.position_secs() / dur) as f32
                } else {
                    0.0
                };
                (e.volume(), pos, dur > 0.0)
            }
            None => (1.0, 0.0, false),
        };
        let dragging_position = matches!(self.main_grab, Some(Hit::Position));
        if dragging_position {
            position = self.main_scrub;
        }
        Ui {
            pressed: match self.main_grab {
                Some(Hit::Button(a)) => Some(a),
                _ => None,
            },
            volume,
            balance: self.balance,
            position,
            has_track,
            dragging_volume: matches!(self.main_grab, Some(Hit::Volume)),
            dragging_balance: matches!(self.main_grab, Some(Hit::Balance)),
            dragging_position,
            shuffle: self.shuffle,
            repeat: self.repeat,
            eq_on: self.eq.is_some(),
            pl_on: self.pl.is_some(),
            clutter_pressed: match self.main_grab {
                Some(Hit::Clutter(b)) => Some(b),
                _ => None,
            },
            always_on_top: self.always_on_top,
            double_size: self.double_size,
        }
    }

    /// Compute the dynamic main-display state (title, time, indicators) from the
    /// engine + playlist. Returned owned so both the normal and shade renders can
    /// borrow it without re-deriving it.
    fn main_display_state(&self) -> MainDisplayState {
        let title = if let Some(q) = &self.jump_query {
            // Show the live search query while "jump to file" is open.
            format!("JUMP TO: {q}")
        } else {
            self.playlist
                .current
                .and_then(|i| self.playlist.tracks.get(i))
                .map(|t| t.title.clone())
                .unwrap_or_else(|| "wac".to_string())
        };
        let (elapsed, dur, state) = match &self.engine {
            Some(e) if e.is_playing() => (
                e.position_secs(),
                e.duration_secs(),
                main_window::PlayState::Playing,
            ),
            Some(e) if e.is_finished() => (0.0, e.duration_secs(), main_window::PlayState::Stopped),
            Some(e) => (
                e.position_secs(),
                e.duration_secs(),
                main_window::PlayState::Paused,
            ),
            None => (0.0, 0.0, main_window::PlayState::Stopped),
        };
        // While scrubbing the position bar, preview the time the track would
        // resume at (where the thumb is), not the live playback position.
        let elapsed = if matches!(self.main_grab, Some(Hit::Position)) && dur > 0.0 {
            self.main_scrub as f64 * dur
        } else {
            elapsed
        };
        // Elapsed or remaining (countdown) depending on the toggle.
        let (time_secs, time_negative) = if self.show_remaining && dur > 0.0 {
            ((dur - elapsed).max(0.0) as u32, true)
        } else {
            (elapsed as u32, false)
        };
        let (bitrate_kbps, sample_rate_hz) = self
            .engine
            .as_ref()
            .map_or((0, 0), |e| (e.track_bitrate(), e.track_sample_rate()));
        let c = self.skin.pledit.normal;
        MainDisplayState {
            title,
            title_color: [c[0] as f32 / 255.0, c[1] as f32 / 255.0, c[2] as f32 / 255.0, 1.0],
            time_secs,
            time_negative,
            state,
            bitrate_kbps,
            sample_rate_hz,
        }
    }

    fn redraw_main(&mut self) {
        let ds = self.main_display_state();
        // Playback fraction for the shade-mode mini seek bar (the live scrub
        // value while dragging it, else the engine position).
        let (position, has_track) = match &self.engine {
            Some(e) => {
                let dur = e.duration_secs();
                let frac = if matches!(self.main_grab, Some(Hit::Position)) {
                    self.main_scrub
                } else if dur > 0.0 {
                    (e.position_secs() / dur) as f32
                } else {
                    0.0
                };
                (frac, dur > 0.0)
            }
            None => (0.0, false),
        };
        let display = main_window::Display {
            title: &ds.title,
            title_color: ds.title_color,
            marquee_px: self.marquee_px,
            time_secs: ds.time_secs,
            time_negative: ds.time_negative,
            state: ds.state,
            stereo: true,
            working: matches!(self.main_grab, Some(Hit::Position)),
            bitrate_kbps: ds.bitrate_kbps,
            sample_rate_hz: ds.sample_rate_hz,
            position,
            has_track,
        };

        if self.shaded {
            let sprites = main_window::shade_sprites(&display);
            if let Some(v) = self.main.as_mut() {
                v.render(&sprites);
            }
            return;
        }

        let ui = self.main_ui();
        let mut sprites = main_window::frame_sprites(&ui);
        // Visualizer: tap recent PCM, compute spectrum + scope, append.
        if let Some(e) = &self.engine {
            let samples = e.peek_samples(512);
            let bars = self
                .analyzer
                .compute(&samples, main_window::VIS_BARS)
                .to_vec();
            let scope_start = samples.len().saturating_sub(main_window::VIS_W as usize);
            main_window::visualizer_sprites(
                &mut sprites,
                self.viz_mode,
                &bars,
                &samples[scope_start..],
                &self.skin.viscolor,
            );
        }
        main_window::display_sprites(&mut sprites, &display);
        if let Some(m) = &self.menu {
            sprites.extend(m.sprites());
        }
        if let Some(v) = self.main.as_mut() {
            v.render(&sprites);
        }
    }

    /// Handle a completed main-window button click.
    fn activate(&mut self, action: Action, event_loop: &ActiveEventLoop) {
        match action {
            Action::Play => {
                // Resume, or (re)start the current/first track if stopped.
                if self.engine.as_ref().is_some_and(|e| e.is_finished())
                    || self.playlist.current.is_none()
                {
                    self.play_index(self.playlist.current.unwrap_or(0));
                } else if let Some(e) = &self.engine {
                    e.play();
                }
            }
            Action::Pause => {
                if let Some(e) = &self.engine {
                    e.pause();
                }
            }
            Action::Stop => {
                if let Some(e) = &self.engine {
                    e.stop();
                }
            }
            Action::Previous => {
                if let Some(c) = self.playlist.current
                    && c > 0
                {
                    self.play_index(c - 1);
                }
            }
            Action::Next => {
                if let Some(c) = self.playlist.current {
                    self.play_index(c + 1);
                }
            }
            Action::Eject => {
                // Add files via a dialog (Winamp's eject opens the file picker).
                let files = rfd::FileDialog::new().pick_files();
                if let Some(files) = files {
                    let was_empty = self.playlist.tracks.is_empty();
                    self.playlist
                        .tracks
                        .extend(files.into_iter().map(track_from));
                    // If nothing was playing, start the first newly-added track.
                    if was_empty && !self.playlist.tracks.is_empty() {
                        self.play_index(0);
                    }
                }
            }
            Action::Minimize => {
                if let Some(v) = &self.main {
                    v.window.set_minimized(true);
                }
            }
            Action::Shade => self.toggle_shade(),
            // The options button drops the main menu just below it.
            Action::Options => self.open_menu(6.0, main_window::TITLEBAR_H),
            Action::Close => event_loop.exit(),
            Action::Shuffle => self.shuffle = !self.shuffle,
            Action::Repeat => self.repeat = !self.repeat,
            Action::EqToggle => self.toggle_window(event_loop, WinKind::Eq),
            Action::PlToggle => self.toggle_window(event_loop, WinKind::Playlist),
        }
    }

    /// Keyboard shortcuts (Winamp-style), handled on the main window.
    fn handle_key(&mut self, key: &Key, event_loop: &ActiveEventLoop) {
        // While the "jump to file" search is open, all keys feed it.
        if self.jump_query.is_some() {
            self.jump_key(key);
            return;
        }
        let nudge_volume = |e: &AudioEngine, d: f32| e.set_volume((e.volume() + d).clamp(0.0, 1.0));
        let seek_by = |e: &AudioEngine, d: f64| {
            let dur = e.duration_secs();
            if dur > 0.0 {
                e.seek((e.position_secs() + d).clamp(0.0, dur));
            }
        };
        match key {
            Key::Character(c) => match c.as_str() {
                "d" | "D" if self.modifiers.control_key() => self.toggle_double_size(),
                "x" | "X" => self.activate(Action::Play, event_loop),
                "c" | "C" => self.activate(Action::Pause, event_loop),
                "v" | "V" => self.activate(Action::Stop, event_loop),
                "b" | "B" => self.activate(Action::Next, event_loop),
                "z" | "Z" => self.activate(Action::Previous, event_loop),
                "r" | "R" => self.repeat = !self.repeat,
                "s" | "S" => self.cycle_skin(),
                // Jump to file: open an incremental playlist search.
                "j" | "J" => self.jump_query = Some(String::new()),
                // Step 1 second back/forward, like a video player. `=` is the
                // unshifted plus key, so "+" works without holding Shift.
                "," | "-" => {
                    if let Some(e) = &self.engine {
                        seek_by(e, -1.0);
                    }
                }
                "." | "+" | "=" => {
                    if let Some(e) = &self.engine {
                        seek_by(e, 1.0);
                    }
                }
                _ => return,
            },
            Key::Named(NamedKey::Space) => {
                // Toggle play/pause.
                if self.engine.as_ref().is_some_and(AudioEngine::is_playing) {
                    self.activate(Action::Pause, event_loop);
                } else {
                    self.activate(Action::Play, event_loop);
                }
            }
            Key::Named(NamedKey::ArrowUp) => {
                if let Some(e) = &self.engine {
                    nudge_volume(e, 0.05);
                }
            }
            Key::Named(NamedKey::ArrowDown) => {
                if let Some(e) = &self.engine {
                    nudge_volume(e, -0.05);
                }
            }
            Key::Named(NamedKey::ArrowRight) => {
                if let Some(e) = &self.engine {
                    seek_by(e, 5.0);
                }
            }
            Key::Named(NamedKey::ArrowLeft) => {
                if let Some(e) = &self.engine {
                    seek_by(e, -5.0);
                }
            }
            _ => return,
        }
        if let Some(v) = &self.main {
            v.request_redraw();
        }
    }

    /// Handle a key while the "jump to file" search is open: type to filter,
    /// Enter plays the match, Backspace edits, Escape cancels.
    fn jump_key(&mut self, key: &Key) {
        match key {
            Key::Named(NamedKey::Escape) => self.jump_query = None,
            Key::Named(NamedKey::Enter) => {
                let m = self.jump_match();
                self.jump_query = None;
                if let Some(i) = m {
                    self.play_index(i);
                }
            }
            Key::Named(NamedKey::Backspace) => {
                if let Some(q) = self.jump_query.as_mut() {
                    q.pop();
                }
                self.update_jump_match();
            }
            Key::Character(c) => {
                if let Some(q) = self.jump_query.as_mut() {
                    q.extend(c.chars().filter(|ch| !ch.is_control()));
                }
                self.update_jump_match();
            }
            _ => {}
        }
        self.redraw_main();
        self.redraw_pl();
    }

    /// First playlist track whose title contains the current jump query.
    fn jump_match(&self) -> Option<usize> {
        let q = self.jump_query.as_deref()?.to_lowercase();
        if q.is_empty() {
            return None;
        }
        self.playlist
            .tracks
            .iter()
            .position(|t| t.title.to_lowercase().contains(&q))
    }

    /// Select and scroll to the current jump match, if any.
    fn update_jump_match(&mut self) {
        if let Some(i) = self.jump_match() {
            self.playlist.select_only(i);
            self.playlist
                .ensure_visible(i, playlist_window::visible_rows(self.pl_size.1));
        }
    }

    fn main_event(&mut self, event_loop: &ActiveEventLoop, event: WindowEvent) {
        // An open options menu intercepts cursor/click input.
        if self.menu.is_some() {
            match &event {
                WindowEvent::CursorMoved { position, .. } => {
                    if let Some(v) = self.main.as_mut() {
                        v.set_cursor(*position);
                    }
                    let (x, y) = self.main.as_ref().map_or((0.0, 0.0), |v| v.cursor);
                    if let Some(m) = self.menu.as_mut() {
                        m.hover(x, y);
                    }
                    self.redraw_main();
                    return;
                }
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                    ..
                } => {
                    let (x, y) = self.main.as_ref().map_or((0.0, 0.0), |v| v.cursor);
                    let action = self.menu.as_ref().and_then(|m| m.action_at(x, y));
                    self.menu = None;
                    if let Some(a) = action {
                        self.invoke(a, event_loop);
                    }
                    self.redraw_main();
                    return;
                }
                _ => {}
            }
        }
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                self.handle_key(&event.logical_key, event_loop);
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                if let Some(v) = self.main.as_mut() {
                    v.scale = scale_factor;
                }
            }
            WindowEvent::Resized(size) => {
                if let Some(v) = self.main.as_mut() {
                    v.resized(size.width, size.height);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(v) = self.main.as_mut() {
                    v.set_cursor(position);
                }
                let x = self.main.as_ref().map_or(0.0, |v| v.cursor.0);
                match self.main_grab {
                    Some(Hit::Volume) => {
                        if let Some(e) = &self.engine {
                            e.set_volume(main_window::volume_from_x(x));
                        }
                        self.redraw_main();
                    }
                    Some(Hit::Balance) => {
                        self.set_balance(main_window::balance_from_x(x));
                        self.redraw_main();
                    }
                    Some(Hit::Position) => {
                        self.main_scrub = if self.shaded {
                            main_window::shade_position_from_x(x)
                        } else {
                            main_window::position_from_x(x)
                        };
                        self.redraw_main();
                    }
                    Some(Hit::Title) => {
                        // Drag the title: moving the mouse right slides the text
                        // right (reveals earlier text), like Winamp.
                        if let Some((gx, gpx)) = self.marquee_grab {
                            self.marquee_px = gpx - (x - gx);
                            self.redraw_main();
                        }
                    }
                    _ => {}
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let (x, y) = self.main.as_ref().map_or((0.0, 0.0), |v| v.cursor);
                // Ignore clicks that fall outside the skin's window shape (on the
                // transparent surround of an irregular skin).
                if !self.shaded && !self.skin.region.contains("normal", x, y) {
                    return;
                }
                let hit = if self.shaded {
                    main_window::shade_hit_test(x, y)
                } else {
                    main_window::hit_test(x, y)
                };
                match hit {
                    Some(hit @ Hit::Button(_)) => {
                        self.main_grab = Some(hit);
                        self.redraw_main();
                    }
                    Some(Hit::Volume) => {
                        self.main_grab = Some(Hit::Volume);
                        if let Some(e) = &self.engine {
                            e.set_volume(main_window::volume_from_x(x));
                        }
                        self.redraw_main();
                    }
                    Some(Hit::Balance) => {
                        self.main_grab = Some(Hit::Balance);
                        self.set_balance(main_window::balance_from_x(x));
                        self.redraw_main();
                    }
                    Some(Hit::Position) => {
                        if self
                            .engine
                            .as_ref()
                            .is_some_and(|e| e.duration_secs() > 0.0)
                        {
                            self.main_grab = Some(Hit::Position);
                            self.main_scrub = if self.shaded {
                                main_window::shade_position_from_x(x)
                            } else {
                                main_window::position_from_x(x)
                            };
                            self.redraw_main();
                        }
                    }
                    Some(Hit::Visualizer) => {
                        self.viz_mode = self.viz_mode.next();
                        self.redraw_main();
                    }
                    Some(Hit::TimeDisplay) => {
                        self.show_remaining = !self.show_remaining;
                        self.redraw_main();
                    }
                    Some(Hit::Logo) => {
                        // The bottom-right Winamp logo toggles the settings panel.
                        self.toggle_window(event_loop, WinKind::Settings);
                        self.redraw_main();
                    }
                    Some(Hit::Clutter(b)) => {
                        use main_window::ClutterButton as Cb;
                        match b {
                            Cb::O => self.open_menu(10.0, 33.0),
                            Cb::A => {
                                self.always_on_top = !self.always_on_top;
                                self.apply_always_on_top();
                            }
                            Cb::I => self.invoke(MenuAction::FileInfo, event_loop),
                            Cb::D => self.toggle_double_size(),
                            Cb::V => self.viz_mode = self.viz_mode.next(),
                        }
                        if !matches!(b, Cb::O) {
                            self.main_grab = Some(Hit::Clutter(b));
                        }
                        self.redraw_main();
                    }
                    Some(Hit::Title) => {
                        // Grab the marquee: pauses auto-scroll and enables drag.
                        self.main_grab = Some(Hit::Title);
                        self.marquee_grab = Some((x, self.marquee_px));
                    }
                    None => {
                        // Titlebar (or the whole shade bar): double-click toggles
                        // shade, a single click starts a window drag.
                        if (self.shaded || y < TITLEBAR_H)
                            && let Some(id) = self.main.as_ref().map(|v| v.window.id())
                        {
                            if self.is_double_title_click(id) {
                                self.toggle_shade();
                                self.redraw_main();
                            } else if let Some(v) = &self.main {
                                let _ = v.window.drag_window();
                            }
                        }
                    }
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                let cursor = self.main.as_ref().map_or((0.0, 0.0), |v| v.cursor);
                let hit = if self.shaded {
                    main_window::shade_hit_test(cursor.0, cursor.1)
                } else {
                    main_window::hit_test(cursor.0, cursor.1)
                };
                match self.main_grab.take() {
                    Some(Hit::Button(action)) => {
                        if hit == Some(Hit::Button(action)) {
                            self.activate(action, event_loop);
                        }
                    }
                    Some(Hit::Position) => {
                        if let Some(e) = &self.engine {
                            let dur = e.duration_secs();
                            if dur > 0.0 {
                                e.seek(self.main_scrub as f64 * dur);
                            }
                        }
                    }
                    Some(Hit::Title) => self.marquee_grab = None,
                    // Set live / toggled on press; nothing to do on release.
                    Some(
                        Hit::Volume
                        | Hit::Balance
                        | Hit::Visualizer
                        | Hit::TimeDisplay
                        | Hit::Logo
                        | Hit::Clutter(_),
                    )
                    | None => {}
                }
                self.redraw_main();
            }
            WindowEvent::RedrawRequested => self.redraw_main(),
            _ => {}
        }
    }

    // --- EQ window ---

    /// Build the EQ window's render state from engine eq settings + grab.
    fn eq_ui(&self) -> eq_window::Ui {
        let (enabled, preamp_db, gains_db) = match &self.engine {
            Some(e) => (
                e.eq_enabled(),
                e.eq_preamp(),
                std::array::from_fn(|i| e.eq_band(i)),
            ),
            None => (false, 0.0, [0.0; 10]),
        };
        eq_window::Ui {
            enabled,
            auto: self.eq_auto,
            preamp_db,
            gains_db,
            dragging: match self.eq_grab {
                Some(eq_window::Hit::Slider(i)) => Some(i),
                _ => None,
            },
            presets_open: self.eq_menu.is_some(),
        }
    }

    fn redraw_eq(&mut self) {
        if self.eq_shaded {
            let volume = self.engine.as_ref().map_or(1.0, AudioEngine::volume);
            let sprites = eq_window::shade_sprites(volume, self.balance);
            if let Some(v) = self.eq.as_mut() {
                v.render(&sprites);
            }
            return;
        }
        let ui = self.eq_ui();
        let colors = eq_graph_colors_f32(&self.skin);
        let mut sprites = eq_window::frame_sprites(&ui, &colors);
        if let Some(m) = &self.eq_menu {
            sprites.extend(m.sprites());
        }
        if let Some(v) = self.eq.as_mut() {
            v.render(&sprites);
        }
    }

    /// Toggle the EQ window between full and shade (collapsed) mode.
    fn toggle_eq_shade(&mut self) {
        self.eq_shaded = !self.eq_shaded;
        let h = if self.eq_shaded {
            eq_window::SHADE_H
        } else {
            CANVAS_H
        };
        if let Some(v) = self.eq.as_mut() {
            v.renderer.set_canvas(CANVAS_W, h);
            let req = LogicalSize::new(CANVAS_W as f64 * v.ui_scale, h as f64 * v.ui_scale);
            v.forced_resize(req);
        }
    }

    /// Open the EQ presets dropdown below the PRESETS button. Lists the built-in
    /// presets followed by Load/Save `.EQF` file actions.
    fn open_eq_presets(&mut self) {
        let mut items: Vec<menu::Item<usize>> = eq_window::PRESET_TABLE
            .iter()
            .enumerate()
            .map(|(i, (label, _))| menu::Item {
                label,
                action: i,
                enabled: true,
            })
            .collect();
        items.push(menu::Item {
            label: "Load file…",
            action: EQ_PRESET_LOAD,
            enabled: true,
        });
        items.push(menu::Item {
            label: "Save file…",
            action: EQ_PRESET_SAVE,
            enabled: true,
        });
        self.eq_menu = Some(menu::Menu::compact(
            217.0,
            30.0,
            items,
            (CANVAS_W, CANVAS_H),
        ));
    }

    /// Dispatch a chosen EQ presets-menu action: a built-in preset, or a `.EQF`
    /// load/save sentinel.
    fn eq_preset_action(&mut self, action: usize) {
        match action {
            EQ_PRESET_LOAD => self.load_eq_preset_file(),
            EQ_PRESET_SAVE => self.save_eq_preset_file(),
            i => self.apply_eq_preset(i),
        }
    }

    /// Apply EQ preset `i` to the engine (band gains, clamped to range).
    fn apply_eq_preset(&mut self, i: usize) {
        if let (Some(e), Some((_, gains))) = (&self.engine, eq_window::PRESET_TABLE.get(i)) {
            for (band, &g) in gains.iter().enumerate() {
                e.set_eq_band(band, g.clamp(-eq_window::GAIN_RANGE, eq_window::GAIN_RANGE));
            }
        }
    }

    /// Apply EQ band gains + preamp (dB), each clamped to the slider range.
    fn apply_eq_gains(&self, preamp_db: f32, gains_db: &[f32; 10]) {
        let Some(e) = &self.engine else { return };
        let clamp = |g: f32| g.clamp(-eq_window::GAIN_RANGE, eq_window::GAIN_RANGE);
        e.set_eq_preamp(clamp(preamp_db));
        for (band, &g) in gains_db.iter().enumerate() {
            e.set_eq_band(band, clamp(g));
        }
    }

    /// Load a `.EQF` preset chosen via a file dialog into the engine.
    fn load_eq_preset_file(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Winamp EQ preset", &["eqf", "q1"])
            .pick_file()
        else {
            return;
        };
        match std::fs::read(&path).ok().and_then(|b| eqf::read(&b)) {
            Some(p) => {
                self.apply_eq_gains(p.preamp_db, &p.gains_db);
                tracing::info!(path = %path.display(), name = %p.name, "loaded EQ preset");
            }
            None => tracing::warn!(path = %path.display(), "not a valid .EQF preset"),
        }
    }

    /// Save the engine's current EQ settings to a `.EQF` file chosen via a dialog.
    fn save_eq_preset_file(&mut self) {
        let Some(e) = &self.engine else { return };
        let preset = eqf::Preset {
            name: "wac preset".into(),
            preamp_db: e.eq_preamp(),
            gains_db: std::array::from_fn(|i| e.eq_band(i)),
        };
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Winamp EQ preset", &["eqf"])
            .set_file_name("preset.eqf")
            .save_file()
        else {
            return;
        };
        if let Err(e) = std::fs::write(&path, eqf::write(&preset)) {
            tracing::warn!(path = %path.display(), error = %e, "failed to save EQ preset");
        }
    }

    /// Apply a drag on EQ slider `i` (0 = preamp) to the engine.
    fn set_eq_slider(&self, i: usize, db: f32) {
        if let Some(e) = &self.engine {
            if i == 0 {
                e.set_eq_preamp(db);
            } else {
                e.set_eq_band(i - 1, db);
            }
        }
    }

    /// Draw on the EQ response graph: set the band under cursor `x` to the gain
    /// at cursor `y` (freehand curve drawing, like Winamp).
    fn draw_eq_graph(&self, x: f32, y: f32) {
        let band = eq_window::graph_band_from_x(x);
        if let Some(e) = &self.engine {
            e.set_eq_band(band, eq_window::graph_gain_from_y(y));
        }
    }

    fn eq_event(&mut self, event: WindowEvent) {
        // An open presets dropdown intercepts cursor/click input.
        if self.eq_menu.is_some() {
            match &event {
                WindowEvent::CursorMoved { position, .. } => {
                    if let Some(v) = self.eq.as_mut() {
                        v.set_cursor(*position);
                    }
                    let (x, y) = self.eq.as_ref().map_or((0.0, 0.0), |v| v.cursor);
                    if let Some(m) = self.eq_menu.as_mut() {
                        m.hover(x, y);
                    }
                    self.redraw_eq();
                    return;
                }
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                    ..
                } => {
                    let (x, y) = self.eq.as_ref().map_or((0.0, 0.0), |v| v.cursor);
                    let preset = self.eq_menu.as_ref().and_then(|m| m.action_at(x, y));
                    self.eq_menu = None;
                    if let Some(i) = preset {
                        self.eq_preset_action(i);
                    }
                    self.redraw_eq();
                    return;
                }
                _ => {}
            }
        }
        match event {
            // Closing the EQ window just hides it; it doesn't quit the app.
            WindowEvent::CloseRequested => self.eq = None,
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                if let Some(v) = self.eq.as_mut() {
                    v.scale = scale_factor;
                }
            }
            WindowEvent::Resized(size) => {
                if let Some(v) = self.eq.as_mut() {
                    v.resized(size.width, size.height);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(v) = self.eq.as_mut() {
                    v.set_cursor(position);
                }
                let x = self.eq.as_ref().map_or(0.0, |v| v.cursor.0);
                match self.eq_grab {
                    Some(eq_window::Hit::Slider(i)) => {
                        let y = self.eq.as_ref().map_or(0.0, |v| v.cursor.1);
                        self.set_eq_slider(i, eq_window::gain_from_y(y));
                        self.redraw_eq();
                    }
                    Some(eq_window::Hit::ShadeVolume) => {
                        if let Some(e) = &self.engine {
                            e.set_volume(eq_window::shade_volume_from_x(x));
                        }
                        self.redraw_eq();
                    }
                    Some(eq_window::Hit::ShadeBalance) => {
                        self.set_balance(eq_window::shade_balance_from_x(x));
                        self.redraw_eq();
                    }
                    Some(eq_window::Hit::Graph) => {
                        let y = self.eq.as_ref().map_or(0.0, |v| v.cursor.1);
                        self.draw_eq_graph(x, y);
                        self.redraw_eq();
                    }
                    _ => {}
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let (x, y) = self.eq.as_ref().map_or((0.0, 0.0), |v| v.cursor);
                let hit = if self.eq_shaded {
                    eq_window::shade_hit_test(x, y)
                } else {
                    eq_window::hit_test(x, y)
                };
                match hit {
                    Some(eq_window::Hit::On) => {
                        if let Some(e) = &self.engine {
                            e.set_eq_enabled(!e.eq_enabled());
                        }
                        self.redraw_eq();
                    }
                    Some(eq_window::Hit::Auto) => {
                        self.eq_auto = !self.eq_auto;
                        // Auto-load a per-track preset immediately if turning on.
                        let path = self
                            .playlist
                            .current
                            .and_then(|i| self.playlist.tracks.get(i))
                            .map(|t| t.path.clone());
                        if self.eq_auto && let Some(path) = path {
                            self.auto_apply_eq_preset(&path);
                        }
                        self.redraw_eq();
                    }
                    Some(eq_window::Hit::Close) => self.eq = None,
                    Some(eq_window::Hit::Shade) => self.toggle_eq_shade(),
                    Some(eq_window::Hit::Presets) => {
                        self.open_eq_presets();
                        self.redraw_eq();
                    }
                    Some(eq_window::Hit::Slider(i)) => {
                        self.eq_grab = Some(eq_window::Hit::Slider(i));
                        self.set_eq_slider(i, eq_window::gain_from_y(y));
                        self.redraw_eq();
                    }
                    Some(eq_window::Hit::ShadeVolume) => {
                        self.eq_grab = Some(eq_window::Hit::ShadeVolume);
                        if let Some(e) = &self.engine {
                            e.set_volume(eq_window::shade_volume_from_x(x));
                        }
                        self.redraw_eq();
                    }
                    Some(eq_window::Hit::ShadeBalance) => {
                        self.eq_grab = Some(eq_window::Hit::ShadeBalance);
                        self.set_balance(eq_window::shade_balance_from_x(x));
                        self.redraw_eq();
                    }
                    Some(eq_window::Hit::Graph) => {
                        self.eq_grab = Some(eq_window::Hit::Graph);
                        self.draw_eq_graph(x, y);
                        self.redraw_eq();
                    }
                    None => {
                        // Titlebar (or the whole shade bar): double-click toggles
                        // shade, a single click drags.
                        if (self.eq_shaded || y < eq_window::TITLEBAR_H)
                            && let Some(id) = self.eq.as_ref().map(|v| v.window.id())
                        {
                            if self.is_double_title_click(id) {
                                self.toggle_eq_shade();
                            } else if let Some(v) = &self.eq {
                                let _ = v.window.drag_window();
                            }
                        }
                    }
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                self.eq_grab = None;
                self.redraw_eq();
            }
            WindowEvent::RedrawRequested => self.redraw_eq(),
            _ => {}
        }
    }

    // --- playlist window ---

    fn redraw_pl(&mut self) {
        let (w, h) = self.pl_size;
        // Shaded: just the collapsed title bar — skip cloning the track list
        // (titles/selection/durations), which is wasted work, especially on the
        // flood of redraws during a live resize.
        if self.pl_shaded {
            let title = self
                .playlist
                .current
                .and_then(|i| self.playlist.tracks.get(i))
                .map(|t| t.title.clone())
                .unwrap_or_default();
            let time = self.engine.as_ref().map_or(0.0, AudioEngine::position_secs);
            let colors = playlist_window::Colors::from_pledit(&self.skin.pledit);
            let sprites = playlist_window::shade_sprites(w, &title, time, &colors);
            if let Some(v) = self.pl.as_mut() {
                v.render(&sprites);
            }
            return;
        }
        let titles = self.playlist.titles();
        let selected = self.playlist.selection_flags();
        let durations = self.playlist.durations();
        let ui = playlist_window::Ui {
            titles: &titles,
            current: self.playlist.current,
            selected: &selected,
            durations: &durations,
            total_secs: self.playlist.total_secs(),
            scroll: self.playlist.scroll,
            scrolling: matches!(self.pl_grab, Some(playlist_window::Hit::ScrollThumb)),
            colors: playlist_window::Colors::from_pledit(&self.skin.pledit),
        };
        let sprites = playlist_window::frame_sprites(&ui, w, h, self.pl_menu, self.pl_menu_hover);
        if let Some(v) = self.pl.as_mut() {
            v.render(&sprites);
        }
    }

    /// Toggle the playlist window between full and shade (collapsed) mode. The
    /// playlist is resizable, so (unlike the fixed windows) we lower its minimum
    /// inner size to let it collapse, then restore the floor on the way back —
    /// rather than `forced_resize`, which would pin the min size permanently.
    fn toggle_pl_shade(&mut self) {
        self.pl_shaded = !self.pl_shaded;
        let (w, h) = if self.pl_shaded {
            (self.pl_size.0, playlist_window::SHADE_H)
        } else {
            self.pl_size
        };
        if let Some(v) = self.pl.as_mut() {
            v.renderer.set_canvas(w, h);
            let f = v.ui_scale;
            let min_h = if self.pl_shaded {
                playlist_window::SHADE_H
            } else {
                playlist_window::MIN_H
            };
            v.window.set_min_inner_size(Some(LogicalSize::new(
                playlist_window::MIN_W as f64 * f,
                min_h as f64 * f,
            )));
            let req = LogicalSize::new(w as f64 * f, h as f64 * f);
            if let Some(new) = v.window.request_inner_size(req) {
                v.renderer.resize(new.width, new.height);
            }
            v.window.request_redraw();
        }
    }

    /// Absolute track index under a visible-row offset, if it maps to a track.
    fn track_at_row(&self, row: usize) -> Option<usize> {
        let idx = self.playlist.scroll + row;
        (idx < self.playlist.tracks.len()).then_some(idx)
    }

    fn pl_event(&mut self, event_loop: &ActiveEventLoop, event: WindowEvent) {
        let (w, h) = self.pl_size;
        // An open flyout menu intercepts cursor/click input.
        if let Some(open) = self.pl_menu {
            match &event {
                WindowEvent::CursorMoved { position, .. } => {
                    if let Some(v) = self.pl.as_mut() {
                        v.set_cursor(*position);
                    }
                    let (x, y) = self.pl.as_ref().map_or((0.0, 0.0), |v| v.cursor);
                    self.pl_menu_hover = playlist_window::flyout_item_at(open, x, y, w, h);
                    self.redraw_pl();
                    return;
                }
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                    ..
                } => {
                    let (x, y) = self.pl.as_ref().map_or((0.0, 0.0), |v| v.cursor);
                    if let Some(i) = playlist_window::flyout_item_at(open, x, y, w, h) {
                        self.pl_menu = None;
                        self.pl_menu_hover = None;
                        self.playlist_flyout(open, i, event_loop);
                    } else if let Some(b) = playlist_window::menu_button_at(x, y, w, h) {
                        // Switch to a different menu button.
                        self.pl_menu = Some(b);
                    } else {
                        self.pl_menu = None; // click outside dismisses
                    }
                    self.redraw_pl();
                    return;
                }
                _ => {}
            }
        }
        match event {
            WindowEvent::CloseRequested => self.pl = None,
            WindowEvent::ModifiersChanged(m) => self.modifiers = m.state(),
            WindowEvent::KeyboardInput { event, .. } if event.state == ElementState::Pressed => {
                match event.logical_key {
                    // Delete removes the selected tracks.
                    Key::Named(NamedKey::Delete) => {
                        self.playlist.remove_selected();
                        self.redraw_pl();
                    }
                    // Ctrl+A selects all.
                    Key::Character(ref c)
                        if c.as_str().eq_ignore_ascii_case("a") && self.modifiers.control_key() =>
                    {
                        self.playlist.select_all();
                        self.redraw_pl();
                    }
                    _ => {}
                }
            }
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                if let Some(v) = self.pl.as_mut() {
                    v.scale = scale_factor;
                }
            }
            WindowEvent::Resized(size) => {
                // Adopt the new size: resize the surface and remap the canvas so
                // sprites stay at skin-pixel scale; the chrome tiles to fit.
                if let Some(v) = self.pl.as_mut() {
                    v.resized(size.width, size.height);
                    if self.pl_shaded {
                        // Shaded: keep the saved full size; only the canvas height
                        // collapses to the title bar.
                        v.renderer
                            .set_canvas(self.pl_size.0, playlist_window::SHADE_H);
                    } else {
                        let f = v.scale * v.ui_scale;
                        // Round to whole skin pixels so the chrome tiles land on the
                        // scene's integer grid (no fractional-scale seams).
                        let lw = (size.width as f64 / f).round() as f32;
                        let lh = (size.height as f64 / f).round() as f32;
                        self.pl_size = (
                            lw.max(playlist_window::MIN_W),
                            lh.max(playlist_window::MIN_H),
                        );
                        v.renderer.set_canvas(self.pl_size.0, self.pl_size.1);
                    }
                }
                self.redraw_pl();
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(v) = self.pl.as_mut() {
                    v.set_cursor(position);
                }
                // Live scrollbar drag.
                if matches!(self.pl_grab, Some(playlist_window::Hit::ScrollThumb)) {
                    let cy = self.pl.as_ref().map_or(0.0, |v| v.cursor.1);
                    self.playlist.scroll =
                        playlist_window::scroll_from_y(cy, h, self.playlist.tracks.len());
                    self.redraw_pl();
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    winit::event::MouseScrollDelta::LineDelta(_, y) => y,
                    winit::event::MouseScrollDelta::PixelDelta(p) => (p.y / 16.0) as f32,
                };
                let rows = playlist_window::visible_rows(h);
                let max_scroll = self.playlist.tracks.len().saturating_sub(rows);
                let delta = (-lines.round()) as i64 * 3; // 3 rows per notch
                let new = (self.playlist.scroll as i64 + delta).clamp(0, max_scroll as i64);
                self.playlist.scroll = new as usize;
                self.redraw_pl();
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let (x, y) = self.pl.as_ref().map_or((0.0, 0.0), |v| v.cursor);
                // Shaded: only the close button and the title-bar (drag /
                // double-click-to-restore) are live.
                if self.pl_shaded {
                    match playlist_window::shade_hit_test(x, y, w) {
                        Some(playlist_window::Hit::Close) => self.pl = None,
                        _ => {
                            if let Some(id) = self.pl.as_ref().map(|v| v.window.id()) {
                                if self.is_double_title_click(id) {
                                    self.toggle_pl_shade();
                                } else if let Some(v) = &self.pl {
                                    let _ = v.window.drag_window();
                                }
                            }
                        }
                    }
                    return;
                }
                // Bottom menu buttons open their flyout.
                if let Some(b) = playlist_window::menu_button_at(x, y, w, h) {
                    self.pl_menu = Some(b);
                    self.pl_menu_hover = None;
                    self.redraw_pl();
                    return;
                }
                match playlist_window::hit_test(x, y, w, h) {
                    Some(playlist_window::Hit::Close) => self.pl = None,
                    Some(playlist_window::Hit::Resize) => {
                        if let Some(v) = &self.pl {
                            let _ = v.window.drag_resize_window(ResizeDirection::SouthEast);
                        }
                    }
                    Some(playlist_window::Hit::ScrollThumb) => {
                        // Grab the scrollbar; jump to the clicked position.
                        self.pl_grab = Some(playlist_window::Hit::ScrollThumb);
                        self.playlist.scroll =
                            playlist_window::scroll_from_y(y, h, self.playlist.tracks.len());
                        self.redraw_pl();
                    }
                    Some(playlist_window::Hit::Mini(m)) => {
                        use playlist_window::Mini;
                        let action = match m {
                            Mini::Prev => Action::Previous,
                            Mini::Play => Action::Play,
                            Mini::Pause => Action::Pause,
                            Mini::Stop => Action::Stop,
                            Mini::Next => Action::Next,
                            Mini::Eject => Action::Eject,
                        };
                        self.activate(action, event_loop);
                        self.redraw_main();
                        self.redraw_pl();
                    }
                    Some(playlist_window::Hit::TitleBar) => {
                        // Double-click shades; a single click drags.
                        if let Some(id) = self.pl.as_ref().map(|v| v.window.id()) {
                            if self.is_double_title_click(id) {
                                self.toggle_pl_shade();
                            } else if let Some(v) = &self.pl {
                                let _ = v.window.drag_window();
                            }
                        }
                    }
                    Some(playlist_window::Hit::Row(row)) => {
                        if let Some(idx) = self.track_at_row(row) {
                            // Double-click (same row, recent) plays; else select,
                            // with ctrl = toggle and shift = range (Winamp-style).
                            let now = Instant::now();
                            let dbl = matches!(self.last_click, Some((r, t))
                                if r == idx && now.duration_since(t) < Duration::from_millis(400));
                            self.last_click = Some((idx, now));
                            if dbl {
                                self.play_index(idx);
                            } else if self.modifiers.control_key() {
                                self.playlist.select_toggle(idx);
                            } else if self.modifiers.shift_key() {
                                self.playlist.select_range(idx);
                            } else {
                                self.playlist.select_only(idx);
                            }
                        }
                        self.pl_grab = Some(playlist_window::Hit::Row(row));
                        self.redraw_pl();
                    }
                    None => {}
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                // Drag-reorder: move the grabbed track to the released row.
                if let Some(playlist_window::Hit::Row(grab_row)) = self.pl_grab {
                    let (x, y) = self.pl.as_ref().map_or((0.0, 0.0), |v| v.cursor);
                    if let (Some(from), Some(playlist_window::Hit::Row(row))) = (
                        self.track_at_row(grab_row),
                        playlist_window::hit_test(x, y, w, h),
                    ) && let Some(to) = self.track_at_row(row)
                        && to != from
                    {
                        self.reorder(from, to);
                    }
                }
                self.pl_grab = None;
                self.redraw_pl();
            }
            WindowEvent::RedrawRequested => self.redraw_pl(),
            _ => {}
        }
    }

    /// Move a track from index `from` to `to`, keeping current/selected aligned.
    fn reorder(&mut self, from: usize, to: usize) {
        let track = self.playlist.tracks.remove(from);
        self.playlist.tracks.insert(to, track);
        // Keep `current` pointing at the same track.
        if let Some(c) = self.playlist.current {
            self.playlist.current = Some(reindex(c, from, to));
        }
        self.playlist.select_only(to);
    }

    // --- prefs (DSP plugins) window ---

    fn redraw_prefs(&mut self) {
        let plugins = self
            .engine
            .as_ref()
            .map(AudioEngine::dsp_plugins)
            .unwrap_or_default();
        // Parameters of the selected plugin — but only while it's enabled, so the
        // panel clears when a plugin is unchecked or nothing is selected.
        let params = match (&self.engine, self.prefs_selected) {
            (Some(e), Some(i)) if i < plugins.len() && plugins[i].1 => e.dsp_params(i),
            _ => Vec::new(),
        };
        let ui = prefs_window::Ui {
            plugins: &plugins,
            selected: self.prefs_selected,
            scroll: self.prefs_scroll,
            params: &params,
        };
        if let Some(v) = self.prefs.as_mut() {
            v.render(&prefs_window::frame_sprites(&ui));
        }
    }

    /// Dismiss the prefs window. Also cancels any in-flight stepper auto-repeat:
    /// the mouse-release that normally stops it never arrives once the window
    /// is gone, which would otherwise leave the event loop spinning at the
    /// repeat interval and ramping the parameter forever.
    fn close_prefs(&mut self) {
        self.prefs = None;
        self.prefs_param_held = None;
    }

    /// Begin a parameter step: apply it once and arm auto-repeat while held.
    fn begin_param_step(&mut self, p: usize, dir: f32) {
        self.step_param(p, dir);
        self.prefs_param_held = Some((p, dir, Instant::now() + REPEAT_DELAY));
    }

    /// Step parameter `p` of the selected plugin by `dir` (±1) × its step size.
    fn step_param(&mut self, p: usize, dir: f32) {
        if let (Some(plugin), Some(e)) = (self.prefs_selected, &self.engine)
            && let Some(param) = e.dsp_params(plugin).get(p)
        {
            let v = (param.value + dir * param.step).clamp(param.min, param.max);
            e.set_dsp_param(plugin, p, v);
        }
        self.redraw_prefs();
    }

    fn prefs_event(&mut self, event: WindowEvent) {
        let count = self.engine.as_ref().map_or(0, |e| e.dsp_plugins().len());
        // Map a hit's visible row offset to an absolute plugin index.
        let abs = |r: usize| r + self.prefs_scroll;
        match event {
            WindowEvent::CloseRequested => self.close_prefs(),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                if let Some(v) = self.prefs.as_mut() {
                    v.scale = scale_factor;
                }
            }
            WindowEvent::Resized(size) => {
                if let Some(v) = self.prefs.as_mut() {
                    v.resized(size.width, size.height);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(v) = self.prefs.as_mut() {
                    v.set_cursor(position);
                }
            }
            WindowEvent::MouseWheel { delta, .. } => {
                let lines = match delta {
                    winit::event::MouseScrollDelta::LineDelta(_, y) => y,
                    winit::event::MouseScrollDelta::PixelDelta(p) => (p.y / 16.0) as f32,
                };
                let max = count.saturating_sub(prefs_window::VISIBLE_ROWS);
                let new = (self.prefs_scroll as i64 - lines.round() as i64).clamp(0, max as i64);
                self.prefs_scroll = new as usize;
                self.redraw_prefs();
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let (x, y) = self.prefs.as_ref().map_or((0.0, 0.0), |v| v.cursor);
                match prefs_window::hit_test(x, y) {
                    Some(prefs_window::Hit::Close) => self.close_prefs(),
                    Some(prefs_window::Hit::TitleBar) => {
                        if let Some(v) = &self.prefs {
                            let _ = v.window.drag_window();
                        }
                    }
                    Some(prefs_window::Hit::Row(r)) if abs(r) < count => {
                        self.prefs_selected = Some(abs(r));
                        self.prefs_grab = Some(prefs_window::Hit::Row(abs(r)));
                        self.redraw_prefs();
                    }
                    // Parameter steppers act on press and auto-repeat while held.
                    Some(prefs_window::Hit::ParamDec(p)) => self.begin_param_step(p, -1.0),
                    Some(prefs_window::Hit::ParamInc(p)) => self.begin_param_step(p, 1.0),
                    _ => {}
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                self.prefs_param_held = None; // stop stepper auto-repeat
                if let (Some(prefs_window::Hit::Row(from)), Some(e)) =
                    (self.prefs_grab.take(), &self.engine)
                {
                    let plugins = e.dsp_plugins();
                    let (x, y) = self.prefs.as_ref().map_or((0.0, 0.0), |v| v.cursor);
                    match prefs_window::hit_test(x, y).map(|h| match h {
                        prefs_window::Hit::Row(r) => prefs_window::Hit::Row(abs(r)),
                        other => other,
                    }) {
                        // Released on the same row → toggle that plugin's enabled
                        // state. The row stays selected (set on press); the params
                        // panel reflects enabled-ness on its own via `redraw_prefs`.
                        Some(prefs_window::Hit::Row(to)) if to == from && from < plugins.len() => {
                            e.set_dsp_enabled(from, !plugins[from].1);
                        }
                        // Released on a different valid row → reorder the chain.
                        Some(prefs_window::Hit::Row(to)) if to < plugins.len() => {
                            e.dsp_swap(from, to);
                            self.prefs_selected = Some(to);
                        }
                        _ => {}
                    }
                }
                self.redraw_prefs();
            }
            WindowEvent::RedrawRequested => self.redraw_prefs(),
            _ => {}
        }
    }

    // --- settings (non-skinned) window ---

    fn redraw_settings(&mut self) {
        let viz = match self.viz_mode {
            main_window::VizMode::Spectrum => "SPECTRUM",
            main_window::VizMode::Scope => "SCOPE",
            main_window::VizMode::Off => "OFF",
        };
        let skin_name = self
            .skin_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("?");
        let ui = settings_window::Ui {
            volume: self.engine.as_ref().map_or(1.0, AudioEngine::volume),
            eq_on: self.engine.as_ref().is_some_and(AudioEngine::eq_enabled),
            replaygain: self
                .engine
                .as_ref()
                .is_some_and(AudioEngine::replaygain_enabled),
            shuffle: self.shuffle,
            repeat: self.repeat,
            viz,
            remaining: self.show_remaining,
            double_size: self.double_size,
            skin: skin_name,
        };
        let sprites = settings_window::frame_sprites(&ui);
        if let Some(v) = self.settings.as_mut() {
            v.render(&sprites);
        }
    }

    /// Apply a settings-panel action, then repaint affected windows.
    fn apply_setting(&mut self, action: settings_window::Action, event_loop: &ActiveEventLoop) {
        use settings_window::Action as A;
        match action {
            A::VolumeDown | A::VolumeUp => {
                if let Some(e) = &self.engine {
                    let d = if matches!(action, A::VolumeUp) {
                        0.05
                    } else {
                        -0.05
                    };
                    e.set_volume((e.volume() + d).clamp(0.0, 1.0));
                }
                self.redraw_main();
            }
            A::ToggleEq => {
                if let Some(e) = &self.engine {
                    e.set_eq_enabled(!e.eq_enabled());
                }
                self.redraw_eq();
            }
            A::ToggleReplayGain => {
                if let Some(e) = &self.engine {
                    e.set_replaygain_enabled(!e.replaygain_enabled());
                }
                self.redraw_settings();
            }
            A::ToggleShuffle => {
                self.shuffle = !self.shuffle;
                self.redraw_main();
            }
            A::ToggleRepeat => {
                self.repeat = !self.repeat;
                self.redraw_main();
            }
            A::CycleViz => {
                self.viz_mode = self.viz_mode.next();
                self.redraw_main();
            }
            A::ToggleTime => {
                self.show_remaining = !self.show_remaining;
                self.redraw_main();
            }
            A::ToggleDoubleSize => self.toggle_double_size(),
            A::CycleSkin => self.cycle_skin(),
            A::OpenDsp => {
                if self.prefs.is_none() {
                    self.toggle_window(event_loop, WinKind::Prefs);
                }
            }
            A::Close => {
                self.settings = None;
                return;
            }
        }
        self.redraw_settings();
    }

    fn settings_event(&mut self, event_loop: &ActiveEventLoop, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => self.settings = None,
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                if let Some(v) = self.settings.as_mut() {
                    v.scale = scale_factor;
                }
            }
            WindowEvent::Resized(size) => {
                if let Some(v) = self.settings.as_mut() {
                    v.resized(size.width, size.height);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(v) = self.settings.as_mut() {
                    v.set_cursor(position);
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let (x, y) = self.settings.as_ref().map_or((0.0, 0.0), |v| v.cursor);
                match settings_window::hit_test(x, y) {
                    Some(action) => self.apply_setting(action, event_loop),
                    None => {
                        if y < 16.0
                            && let Some(v) = &self.settings
                        {
                            let _ = v.window.drag_window();
                        }
                    }
                }
            }
            WindowEvent::RedrawRequested => self.redraw_settings(),
            _ => {}
        }
    }
}

/// New index of an item originally at `c` after moving `from` → `to`.
fn reindex(c: usize, from: usize, to: usize) -> usize {
    if c == from {
        to
    } else if from < c && c <= to {
        c - 1
    } else if to <= c && c < from {
        c + 1
    } else {
        c
    }
}

impl App {
    /// Handle a window `Moved` event for docking. Dragging the **main** window
    /// carries any flush-docked companions with it; dragging a **secondary**
    /// window magnetically snaps it to the others' edges. No-op where the
    /// platform forbids positioning (Wayland), where `Moved` is also meaningless.
    fn handle_dock_move(&mut self, id: WindowId, pos: PhysicalPosition<i32>) {
        if !positioning_supported() {
            return;
        }
        if self.main.as_ref().is_some_and(|v| v.window.id() == id) {
            self.move_docked_group(pos);
        } else {
            self.snap_secondary(id, pos);
        }
    }

    /// Move companions that are flush-docked to the main window by the same
    /// delta the main window just moved.
    fn move_docked_group(&mut self, new: PhysicalPosition<i32>) {
        let old = self.last_main_pos.replace([new.x, new.y]);
        // First Moved only records the baseline (and main must still exist).
        let (Some(main), Some(old)) = (&self.main, old) else {
            return;
        };
        let (dx, dy) = (new.x - old[0], new.y - old[1]);
        if dx == 0 && dy == 0 {
            return;
        }
        let ms = main.window.outer_size();
        let old_main = dock::Rect::new(old[0], old[1], ms.width as i32, ms.height as i32);
        for v in [&self.eq, &self.pl, &self.prefs, &self.settings]
            .into_iter()
            .flatten()
        {
            if let Some(c) = view_rect(v)
                && dock::is_docked(c, old_main, DOCK_TOLERANCE)
            {
                v.window
                    .set_outer_position(PhysicalPosition::new(c.x + dx, c.y + dy));
            }
        }
    }

    /// Snap the just-moved secondary window `id` to the edges of the other open
    /// windows. Idempotent (an already-aligned window stays put), so applying
    /// the snapped position can't loop.
    fn snap_secondary(&self, id: WindowId, pos: PhysicalPosition<i32>) {
        let all = || {
            [&self.main, &self.eq, &self.pl, &self.prefs, &self.settings]
                .into_iter()
                .flatten()
        };
        let Some(moved) = all().find(|v| v.window.id() == id) else {
            return;
        };
        let Some(mut m) = view_rect(moved) else {
            return;
        };
        // Trust the event's position over a possibly-stale queried one.
        m.x = pos.x;
        m.y = pos.y;
        let anchors: Vec<dock::Rect> = all()
            .filter(|v| v.window.id() != id)
            .filter_map(view_rect)
            .collect();
        let (sx, sy) = dock::snapped(m, &anchors);
        if (sx, sy) != (pos.x, pos.y) {
            moved
                .window
                .set_outer_position(PhysicalPosition::new(sx, sy));
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.main.is_some() {
            return;
        }
        let ui_scale = self.ui_scale();
        self.main = Some(View::new(event_loop, &self.skin, "wac", ui_scale));
        // Restore the secondary windows that were open at last exit. On a true
        // first run the config defaults reproduce Winamp's startup layout:
        // EQ + playlist shown, the DSP plugins and settings panels hidden.
        if self.init_show_eq {
            self.eq = Some(View::new(event_loop, &self.skin, "wac — equalizer", ui_scale));
        }
        if self.init_show_pl {
            self.pl = Some(self.new_pl_view(event_loop));
        }
        if self.init_show_prefs {
            self.prefs = Some(View::sized(
                event_loop,
                &self.skin,
                "wac — dsp plugins",
                prefs_window::W,
                prefs_window::H,
                None,
                ui_scale,
            ));
        }
        if self.init_show_settings {
            self.settings = Some(View::sized(
                event_loop,
                &self.skin,
                "wac — settings",
                settings_window::W,
                settings_window::H,
                None,
                ui_scale,
            ));
        }
        // Restore saved window positions (no-op under Wayland). On a true first
        // run there are none yet, so place main/EQ/playlist in Winamp's stacked
        // default; the hidden DSP/settings panels keep the OS default until shown.
        self.restore_positions();
        // Shape the main window to the skin's region polygon, if any.
        self.apply_main_region_mask();
        // Paint each window's first frame now (while still hidden) so it reveals
        // already skinned rather than flashing blank — and so backends that won't
        // deliver RedrawRequested to a hidden window still get an initial paint.
        self.redraw_main();
        self.redraw_eq();
        self.redraw_pl();
        self.redraw_prefs();
        self.redraw_settings();
        if self.always_on_top {
            self.apply_always_on_top();
        }
        // Pre-queue the track after the restored/initial one for gapless playback.
        self.enqueue_next();
        tracing::info!(textures = self.skin.bitmaps.len(), "windows ready");
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        // Window moved (drag): run magnetic docking. The per-window handlers
        // don't use Moved, so this consumes it.
        if let WindowEvent::Moved(pos) = &event {
            self.handle_dock_move(id, *pos);
            return;
        }
        if self.main.as_ref().is_some_and(|v| v.window.id() == id) {
            self.main_event(event_loop, event);
        } else if self.eq.as_ref().is_some_and(|v| v.window.id() == id) {
            self.eq_event(event);
        } else if self.pl.as_ref().is_some_and(|v| v.window.id() == id) {
            self.pl_event(event_loop, event);
        } else if self.prefs.as_ref().is_some_and(|v| v.window.id() == id) {
            self.prefs_event(event);
        } else if self.settings.as_ref().is_some_and(|v| v.window.id() == id) {
            self.settings_event(event_loop, event);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // Gapless: the decoder may have flowed into the pre-queued track. Sync the
        // playlist's current index and queue the following track.
        let ac = self.engine.as_ref().map_or(0, AudioEngine::advance_count);
        let mut advanced = false;
        while ac > self.last_advance {
            self.last_advance += 1;
            if let Some(n) = self.enqueued.filter(|&n| n < self.playlist.tracks.len()) {
                self.playlist.current = Some(n);
                self.playlist.select_only(n);
                self.playlist
                    .ensure_visible(n, playlist_window::visible_rows(self.pl_size.1));
            }
            self.enqueue_next();
            advanced = true;
        }
        if advanced {
            self.was_finished = false;
            if let Some(v) = &self.main {
                v.request_redraw();
            }
            if let Some(v) = &self.pl {
                v.request_redraw();
            }
        }

        // Auto-advance fallback: when a track ends with nothing queued (end of
        // playlist), the `was_finished` latch advances once (which pauses).
        let finished = self.engine.as_ref().is_some_and(AudioEngine::is_finished);
        if finished && !self.was_finished {
            self.advance();
        }
        self.was_finished = finished;

        let now = Instant::now();
        // Earliest time we must wake up again (None = wait for the next event).
        let mut wake: Option<Instant> = None;

        // Auto-repeat a held parameter stepper in the prefs window.
        if let Some((p, dir, due)) = self.prefs_param_held {
            if now >= due {
                self.step_param(p, dir);
                let due = now + REPEAT_INTERVAL;
                self.prefs_param_held = Some((p, dir, due));
                wake = Some(due);
            } else {
                wake = Some(due);
            }
        }

        // While playing, repaint the main window periodically so the position
        // bar advances.
        let playing = self.engine.as_ref().is_some_and(AudioEngine::is_playing);
        if playing {
            // Auto-scroll the title (paused while the user is dragging it).
            if !matches!(self.main_grab, Some(Hit::Title)) {
                self.marquee_px += 0.3; // ~6 px/s at the 50 ms tick
            }
            let tick = now + TICK;
            wake = Some(wake.map_or(tick, |w| w.min(tick)));
            if let Some(v) = &self.main {
                v.request_redraw();
            }
            // Keep the shaded playlist's mini time readout advancing too.
            if self.pl_shaded && let Some(v) = &self.pl {
                v.request_redraw();
            }
        }

        match wake {
            Some(t) => event_loop.set_control_flow(ControlFlow::WaitUntil(t)),
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }
}

/// Initialize `tracing` with an env-filter. Override verbosity via `RUST_LOG`,
/// e.g. `RUST_LOG=debug`.
fn init_tracing() {
    use tracing_subscriber::{EnvFilter, fmt};

    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    fmt().with_env_filter(filter).init();
}

#[cfg(test)]
mod tests {
    use super::{Playlist, Track, reindex};
    use std::path::PathBuf;

    /// Build a playlist from titles, with a current index and selected rows.
    fn pl(titles: &[&str], current: Option<usize>, selected: &[usize]) -> Playlist {
        Playlist {
            tracks: titles
                .iter()
                .map(|t| Track {
                    path: PathBuf::from(format!("/m/{t}.mp3")),
                    title: t.to_string(),
                    duration: None,
                })
                .collect(),
            current,
            selected: selected.iter().copied().collect(),
            anchor: None,
            scroll: 0,
        }
    }

    fn titles(p: &Playlist) -> Vec<String> {
        p.tracks.iter().map(|t| t.title.clone()).collect()
    }

    #[test]
    fn remove_selected_drops_rows_and_remaps_current() {
        // Remove rows 1 and 3 of [a b c d e], current = c (2).
        let mut p = pl(&["a", "b", "c", "d", "e"], Some(2), &[1, 3]);
        p.remove_selected();
        assert_eq!(titles(&p), ["a", "c", "e"]);
        assert_eq!(p.current, Some(1)); // c moved from index 2 → 1
        assert!(p.selected.is_empty());
    }

    #[test]
    fn crop_keeps_only_selected() {
        // Keep rows 1 and 3 of [a b c d e], current = b (1).
        let mut p = pl(&["a", "b", "c", "d", "e"], Some(1), &[1, 3]);
        p.crop_to_selection();
        assert_eq!(titles(&p), ["b", "d"]);
        assert_eq!(p.current, Some(0)); // b kept, now at 0
        assert_eq!(p.selected, [0, 1].into_iter().collect());
    }

    #[test]
    fn invert_selection_flips_membership() {
        let mut p = pl(&["a", "b", "c", "d"], None, &[0, 2]);
        p.invert_selection();
        assert_eq!(p.selected, [1, 3].into_iter().collect());
    }

    #[test]
    fn sort_by_title_keeps_current_and_selection_on_their_tracks() {
        // [d b a c], current = "a" (2), selected = {"d"(0), "a"(2)}.
        let mut p = pl(&["d", "b", "a", "c"], Some(2), &[0, 2]);
        p.sort_by_key(|t| t.title.clone());
        assert_eq!(titles(&p), ["a", "b", "c", "d"]);
        assert_eq!(p.current, Some(0)); // "a" now at 0
        assert_eq!(p.selected, [0, 3].into_iter().collect()); // "a"→0, "d"→3
    }

    #[test]
    fn select_range_covers_anchor_to_target() {
        let mut p = pl(&["a", "b", "c", "d", "e"], None, &[]);
        p.select_only(1); // anchor = 1
        p.select_range(3);
        assert_eq!(p.selected, [1, 2, 3].into_iter().collect());
    }

    #[test]
    fn reindex_tracks_the_moved_and_shifted_items() {
        // Move item 0 → 3 in a 5-list: 0 lands at 3; 1,2,3 shift down one.
        assert_eq!(reindex(0, 0, 3), 3);
        assert_eq!(reindex(1, 0, 3), 0);
        assert_eq!(reindex(3, 0, 3), 2);
        assert_eq!(reindex(4, 0, 3), 4); // outside the moved range
        // Move item 4 → 1: 4 lands at 1; 1,2,3 shift up one.
        assert_eq!(reindex(4, 4, 1), 1);
        assert_eq!(reindex(1, 4, 1), 2);
        assert_eq!(reindex(0, 4, 1), 0);
    }
}
