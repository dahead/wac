//! wac — a Wayland-native, Winamp-skinned MP3 player.
//!
//! Entry point and glue: owns the event loop and the window, and (later) the
//! wiring between skin button hits and audio commands. See `ROADMAP.md`.
//!
//! Phase Facade: load a `.wsz` skin, composite the main window from its sprites,
//! and handle button presses (visible depress + emitted [`Action`]s), title-bar
//! drag, and the close button. Actions are logged for now; audio comes in Playback.

mod eq_window;
mod main_window;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use audio::AudioEngine;
use main_window::{Action, CANVAS_H, CANVAS_W, Hit, TITLEBAR_H, Ui};
use skin::Skin;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

/// Position-bar/visualizer refresh interval while playing (~20 fps).
const TICK: Duration = Duration::from_millis(50);

const DEFAULT_SKIN: &str = "skins/base-2.91.wsz";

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

    let skin = match Skin::load(&args.skin) {
        Ok(s) => {
            tracing::info!(path = %args.skin.display(), sheets = s.bitmaps.len(), "skin loaded");
            s
        }
        Err(e) => {
            tracing::error!(path = %args.skin.display(), error = %e, "failed to load skin");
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

    // Open the audio output; continue without sound if it fails.
    let engine = match AudioEngine::new() {
        Ok(e) => Some(e),
        Err(e) => {
            tracing::error!(error = %e, "audio init failed; continuing without sound");
            None
        }
    };
    // Auto-load and play a track passed with `--play`.
    if let (Some(eng), Some(track)) = (&engine, &args.play) {
        eng.load(track);
        eng.play();
    }

    let event_loop = EventLoop::new().expect("create event loop");
    event_loop.set_control_flow(ControlFlow::Wait);

    let mut app = App::new(skin, engine, args.play);
    event_loop.run_app(&mut app).expect("run event loop");

    tracing::info!("wac exiting");
}

/// `--probe`: decode a file fully and report stats.
fn do_probe(path: &Path) {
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
    let engine = match AudioEngine::new() {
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

    engine.pause();
    nap(300);
    let after_pause = engine.position_secs(); // ~unchanged from after_play

    engine.seek(2.0);
    engine.play();
    nap(500);
    let after_seek = engine.position_secs(); // ~2.5

    tracing::info!(
        after_play,
        after_pause,
        after_seek,
        volume = engine.volume(),
        duration = engine.duration_secs(),
        "selftest"
    );
}

/// Command-line arguments.
struct Args {
    skin: PathBuf,
    /// `--play <mp3>`: load and start this track on launch (also used by Eject).
    play: Option<PathBuf>,
    /// `--shot <png>`: render one main-window frame to a PNG and exit.
    shot: Option<PathBuf>,
    /// `--shot-eq <png>`: render one EQ-window frame to a PNG and exit.
    shot_eq: Option<PathBuf>,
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
        let mut play = None;
        let mut shot = None;
        let mut shot_eq = None;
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
                "--play" => play = take(&mut i),
                "--shot" => shot = take(&mut i),
                "--shot-eq" => shot_eq = take(&mut i),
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
            skin: skin.unwrap_or_else(|| PathBuf::from(DEFAULT_SKIN)),
            play,
            shot,
            shot_eq,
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
    let sprites = main_window::frame_sprites(&ui);
    let w = CANVAS_W as u32;
    let h = CANVAS_H as u32;
    let rgba = render::capture_offscreen(w, h, &textures, &sprites);
    image::save_buffer(path, &rgba, w, h, image::ColorType::Rgba8).expect("write png");
    tracing::info!(path = %path.display(), "wrote screenshot");
}

/// Render the EQ window once headlessly (with a sample gain curve) to a PNG.
fn save_eq_screenshot(skin: &Skin, path: &std::path::Path) {
    let textures: Vec<(&str, &[u8], u32, u32)> = skin
        .bitmaps
        .iter()
        .map(|(k, b)| (*k, b.rgba.as_slice(), b.width, b.height))
        .collect();
    let ui = eq_window::Ui {
        enabled: true,
        preamp_db: 6.0,
        gains_db: [12.0, 9.0, 4.0, 0.0, -4.0, -8.0, -4.0, 2.0, 7.0, 11.0],
        dragging: None,
    };
    let sprites = eq_window::frame_sprites(&ui);
    let w = CANVAS_W as u32;
    let h = CANVAS_H as u32;
    let rgba = render::capture_offscreen(w, h, &textures, &sprites);
    image::save_buffer(path, &rgba, w, h, image::ColorType::Rgba8).expect("write png");
    tracing::info!(path = %path.display(), "wrote EQ screenshot");
}

/// One on-screen window: its winit handle, wgpu renderer, scale, and cursor.
struct View {
    window: Arc<Window>,
    renderer: render::Renderer,
    /// Scale factor, to map physical cursor coords to canvas space.
    scale: f64,
    /// Last cursor position in canvas (skin) coordinates.
    cursor: (f32, f32),
}

impl View {
    /// Create a frameless, transparent 275×116 window with its own renderer,
    /// preloaded with the skin's textures.
    fn new(event_loop: &ActiveEventLoop, skin: &Skin, title: &str) -> Self {
        let attrs = Window::default_attributes()
            .with_title(title)
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false)
            .with_inner_size(LogicalSize::new(CANVAS_W as f64, CANVAS_H as f64));
        let window = Arc::new(event_loop.create_window(attrs).expect("create window"));
        let scale = window.scale_factor();
        let size = window.inner_size();
        let mut renderer =
            render::Renderer::new(window.clone(), size.width, size.height, CANVAS_W, CANVAS_H);
        for (file, bmp) in &skin.bitmaps {
            renderer.upload_texture(file, &bmp.rgba, bmp.width, bmp.height);
        }
        window.request_redraw();
        Self {
            window,
            renderer,
            scale,
            cursor: (0.0, 0.0),
        }
    }

    fn set_cursor(&mut self, pos: PhysicalPosition<f64>) {
        self.cursor = ((pos.x / self.scale) as f32, (pos.y / self.scale) as f32);
    }

    fn request_redraw(&self) {
        self.window.request_redraw();
    }
}

struct App {
    skin: Skin,
    /// Audio output (None if the device couldn't be opened).
    engine: Option<AudioEngine>,
    /// Track to (re)load on Eject, if any (from `--play`).
    track: Option<PathBuf>,
    main: Option<View>,
    eq: Option<View>,
    /// Main window: what the mouse is grabbing (button press or slider drag).
    main_grab: Option<Hit>,
    /// Position fraction while dragging the main position bar.
    main_scrub: f32,
    /// EQ window: slider/button currently grabbed.
    eq_grab: Option<eq_window::Hit>,
}

impl App {
    fn new(skin: Skin, engine: Option<AudioEngine>, track: Option<PathBuf>) -> Self {
        Self {
            skin,
            engine,
            track,
            main: None,
            eq: None,
            main_grab: None,
            main_scrub: 0.0,
            eq_grab: None,
        }
    }

    // --- main window ---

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
            position,
            has_track,
            dragging_volume: matches!(self.main_grab, Some(Hit::Volume)),
            dragging_position,
        }
    }

    fn redraw_main(&mut self) {
        let ui = self.main_ui();
        if let Some(v) = self.main.as_mut() {
            v.renderer.render(&main_window::frame_sprites(&ui));
        }
    }

    /// Handle a completed main-window button click.
    fn activate(&mut self, action: Action, event_loop: &ActiveEventLoop) {
        match action {
            Action::Play => {
                if let Some(e) = &self.engine {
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
            Action::Eject => {
                // No file dialog yet (Burnish); reload the `--play` track if known.
                match (&self.engine, &self.track) {
                    (Some(e), Some(track)) => {
                        e.load(track);
                        e.play();
                    }
                    _ => tracing::info!("eject: no file picker yet (pass --play <mp3>)"),
                }
            }
            Action::Minimize => {
                if let Some(v) = &self.main {
                    v.window.set_minimized(true);
                }
            }
            Action::Close => event_loop.exit(),
            other => tracing::info!(?other, "button activated"),
        }
    }

    fn main_event(&mut self, event_loop: &ActiveEventLoop, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                if let Some(v) = self.main.as_mut() {
                    v.scale = scale_factor;
                }
            }
            WindowEvent::Resized(size) => {
                if let Some(v) = self.main.as_mut() {
                    v.renderer.resize(size.width, size.height);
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
                    Some(Hit::Position) => {
                        self.main_scrub = main_window::position_from_x(x);
                        self.redraw_main();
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
                match main_window::hit_test(x, y) {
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
                    Some(Hit::Position) => {
                        if self
                            .engine
                            .as_ref()
                            .is_some_and(|e| e.duration_secs() > 0.0)
                        {
                            self.main_grab = Some(Hit::Position);
                            self.main_scrub = main_window::position_from_x(x);
                            self.redraw_main();
                        }
                    }
                    None => {
                        if y < TITLEBAR_H
                            && let Some(v) = &self.main
                        {
                            let _ = v.window.drag_window();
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
                match self.main_grab.take() {
                    Some(Hit::Button(action)) => {
                        if main_window::hit_test(cursor.0, cursor.1) == Some(Hit::Button(action)) {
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
                    Some(Hit::Volume) | None => {}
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
            preamp_db,
            gains_db,
            dragging: match self.eq_grab {
                Some(eq_window::Hit::Slider(i)) => Some(i),
                _ => None,
            },
        }
    }

    fn redraw_eq(&mut self) {
        let ui = self.eq_ui();
        if let Some(v) = self.eq.as_mut() {
            v.renderer.render(&eq_window::frame_sprites(&ui));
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

    fn eq_event(&mut self, event: WindowEvent) {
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
                    v.renderer.resize(size.width, size.height);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(v) = self.eq.as_mut() {
                    v.set_cursor(position);
                }
                if let Some(eq_window::Hit::Slider(i)) = self.eq_grab {
                    let y = self.eq.as_ref().map_or(0.0, |v| v.cursor.1);
                    self.set_eq_slider(i, eq_window::gain_from_y(y));
                    self.redraw_eq();
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let (x, y) = self.eq.as_ref().map_or((0.0, 0.0), |v| v.cursor);
                match eq_window::hit_test(x, y) {
                    Some(eq_window::Hit::On) => {
                        if let Some(e) = &self.engine {
                            e.set_eq_enabled(!e.eq_enabled());
                        }
                        self.redraw_eq();
                    }
                    Some(eq_window::Hit::Close) => self.eq = None,
                    Some(eq_window::Hit::Slider(i)) => {
                        self.eq_grab = Some(eq_window::Hit::Slider(i));
                        self.set_eq_slider(i, eq_window::gain_from_y(y));
                        self.redraw_eq();
                    }
                    None => {
                        if y < eq_window::TITLEBAR_H
                            && let Some(v) = &self.eq
                        {
                            let _ = v.window.drag_window();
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
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.main.is_some() {
            return;
        }
        self.main = Some(View::new(event_loop, &self.skin, "wac"));
        self.eq = Some(View::new(event_loop, &self.skin, "wac — equalizer"));
        tracing::info!(textures = self.skin.bitmaps.len(), "windows ready");
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        if self.main.as_ref().is_some_and(|v| v.window.id() == id) {
            self.main_event(event_loop, event);
        } else if self.eq.as_ref().is_some_and(|v| v.window.id() == id) {
            self.eq_event(event);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // While playing, repaint the main window periodically so the position
        // bar advances.
        let playing = self.engine.as_ref().is_some_and(AudioEngine::is_playing);
        if playing {
            event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + TICK));
            if let Some(v) = &self.main {
                v.request_redraw();
            }
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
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
