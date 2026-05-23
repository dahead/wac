//! wac — a Wayland-native, Winamp-skinned MP3 player.
//!
//! Entry point and glue: owns the event loop and the window, and (later) the
//! wiring between skin button hits and audio commands. See `ROADMAP.md`.
//!
//! Phase Facade: load a `.wsz` skin, composite the main window from its sprites,
//! and handle button presses (visible depress + emitted [`Action`]s), title-bar
//! drag, and the close button. Actions are logged for now; audio comes in Playback.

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
    /// `--shot <png>`: render one frame to a PNG and exit.
    shot: Option<PathBuf>,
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

struct App {
    skin: Skin,
    /// Audio output (None if the device couldn't be opened).
    engine: Option<AudioEngine>,
    /// Track to (re)load on Eject, if any (from `--play`).
    track: Option<PathBuf>,
    window: Option<Arc<Window>>,
    renderer: Option<render::Renderer>,
    /// Window scale factor, to map physical cursor coords to canvas space.
    scale: f64,
    /// Last cursor position in canvas (skin) coordinates.
    cursor: (f32, f32),
    /// What the mouse is currently grabbing (button press or slider drag).
    grab: Option<Hit>,
    /// Position fraction while dragging the position bar.
    scrub: f32,
}

impl App {
    fn new(skin: Skin, engine: Option<AudioEngine>, track: Option<PathBuf>) -> Self {
        Self {
            skin,
            engine,
            track,
            window: None,
            renderer: None,
            scale: 1.0,
            cursor: (0.0, 0.0),
            grab: None,
            scrub: 0.0,
        }
    }

    fn request_redraw(&self) {
        if let Some(w) = &self.window {
            w.request_redraw();
        }
    }

    /// Build the current UI render-state from engine + grab state.
    fn ui(&self) -> Ui {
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
        let dragging_position = matches!(self.grab, Some(Hit::Position));
        if dragging_position {
            position = self.scrub;
        }
        Ui {
            pressed: match self.grab {
                Some(Hit::Button(a)) => Some(a),
                _ => None,
            },
            volume,
            position,
            has_track,
            dragging_volume: matches!(self.grab, Some(Hit::Volume)),
            dragging_position,
        }
    }

    /// Recompute the frame and submit it.
    fn redraw(&mut self) {
        let ui = self.ui();
        if let Some(r) = self.renderer.as_mut() {
            r.render(&main_window::frame_sprites(&ui));
        }
    }

    /// Handle a completed click (press + release on the same button).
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
                if let Some(w) = &self.window {
                    w.set_minimized(true);
                }
            }
            Action::Close => event_loop.exit(),
            other => tracing::info!(?other, "button activated"),
        }
    }
}

impl ApplicationHandler for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title("wac")
            .with_decorations(false)
            .with_transparent(true)
            .with_resizable(false)
            .with_inner_size(LogicalSize::new(CANVAS_W as f64, CANVAS_H as f64));
        let window = Arc::new(event_loop.create_window(attrs).expect("create main window"));

        self.scale = window.scale_factor();
        let size = window.inner_size();
        let mut renderer =
            render::Renderer::new(window.clone(), size.width, size.height, CANVAS_W, CANVAS_H);

        // Upload every decoded sheet as a texture, keyed by its sheet filename.
        for (file, bmp) in &self.skin.bitmaps {
            renderer.upload_texture(file, &bmp.rgba, bmp.width, bmp.height);
        }
        tracing::info!(textures = self.skin.bitmaps.len(), "main window ready");

        window.request_redraw();
        self.window = Some(window);
        self.renderer = Some(renderer);
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),

            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                self.scale = scale_factor;
            }

            WindowEvent::Resized(size) => {
                if let Some(r) = self.renderer.as_mut() {
                    r.resize(size.width, size.height);
                }
            }

            WindowEvent::CursorMoved { position, .. } => {
                let lp: PhysicalPosition<f64> = position;
                self.cursor = ((lp.x / self.scale) as f32, (lp.y / self.scale) as f32);
                match self.grab {
                    Some(Hit::Volume) => {
                        if let Some(e) = &self.engine {
                            e.set_volume(main_window::volume_from_x(self.cursor.0));
                        }
                        self.request_redraw();
                    }
                    Some(Hit::Position) => {
                        self.scrub = main_window::position_from_x(self.cursor.0);
                        self.request_redraw();
                    }
                    _ => {}
                }
            }

            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let (x, y) = self.cursor;
                match main_window::hit_test(x, y) {
                    Some(hit @ Hit::Button(_)) => {
                        self.grab = Some(hit);
                        self.request_redraw();
                    }
                    Some(Hit::Volume) => {
                        self.grab = Some(Hit::Volume);
                        if let Some(e) = &self.engine {
                            e.set_volume(main_window::volume_from_x(x));
                        }
                        self.request_redraw();
                    }
                    Some(Hit::Position) => {
                        // Only scrub if a track with a known duration is loaded.
                        if self
                            .engine
                            .as_ref()
                            .is_some_and(|e| e.duration_secs() > 0.0)
                        {
                            self.grab = Some(Hit::Position);
                            self.scrub = main_window::position_from_x(x);
                            self.request_redraw();
                        }
                    }
                    None => {
                        if y < TITLEBAR_H {
                            // Drag the window from the title bar (Wayland-friendly).
                            if let Some(w) = &self.window {
                                let _ = w.drag_window();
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
                match self.grab.take() {
                    Some(Hit::Button(action)) => {
                        // Only fire if the release lands on the same button.
                        if main_window::hit_test(self.cursor.0, self.cursor.1)
                            == Some(Hit::Button(action))
                        {
                            self.activate(action, event_loop);
                        }
                    }
                    Some(Hit::Position) => {
                        if let Some(e) = &self.engine {
                            let dur = e.duration_secs();
                            if dur > 0.0 {
                                e.seek(self.scrub as f64 * dur);
                            }
                        }
                    }
                    Some(Hit::Volume) | None => {}
                }
                self.request_redraw();
            }

            WindowEvent::RedrawRequested => self.redraw(),

            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // While playing, repaint periodically so the position bar advances.
        let playing = self.engine.as_ref().is_some_and(AudioEngine::is_playing);
        if playing {
            event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + TICK));
            self.request_redraw();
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
