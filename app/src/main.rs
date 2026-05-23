//! wac — a Wayland-native, Winamp-skinned MP3 player.
//!
//! Entry point and glue: owns the event loop and the window, and (later) the
//! wiring between skin button hits and audio commands. See `ROADMAP.md`.
//!
//! Phase Facade: load a `.wsz` skin, composite the main window from its sprites,
//! and handle button presses (visible depress + emitted [`Action`]s), title-bar
//! drag, and the close button. Actions are logged for now; audio comes in Playback.

mod main_window;

use std::path::PathBuf;
use std::sync::Arc;

use main_window::{Action, CANVAS_H, CANVAS_W, TITLEBAR_H};
use skin::Skin;
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

const DEFAULT_SKIN: &str = "skins/base-2.91.wsz";

fn main() {
    init_tracing();
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "wac starting");

    let args = Args::parse();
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

    let event_loop = EventLoop::new().expect("create event loop");
    event_loop.set_control_flow(ControlFlow::Wait);

    let mut app = App::new(skin);
    event_loop.run_app(&mut app).expect("run event loop");

    tracing::info!("wac exiting");
}

/// Command-line arguments.
struct Args {
    skin: PathBuf,
    /// `--shot <png>`: render one frame to a PNG and exit.
    shot: Option<PathBuf>,
    /// `--press <button>`: which button to draw depressed in the shot.
    press: Option<Action>,
}

impl Args {
    fn parse() -> Self {
        let raw: Vec<String> = std::env::args().skip(1).collect();
        let mut skin = None;
        let mut shot = None;
        let mut press = None;
        let mut i = 0;
        while i < raw.len() {
            match raw[i].as_str() {
                "--shot" => {
                    shot = raw.get(i + 1).map(PathBuf::from);
                    i += 2;
                }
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
            shot,
            press,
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
    let sprites = main_window::frame_sprites(skin, pressed);
    let w = CANVAS_W as u32;
    let h = CANVAS_H as u32;
    let rgba = render::capture_offscreen(w, h, &textures, &sprites);
    image::save_buffer(path, &rgba, w, h, image::ColorType::Rgba8).expect("write png");
    tracing::info!(path = %path.display(), "wrote screenshot");
}

struct App {
    skin: Skin,
    window: Option<Arc<Window>>,
    renderer: Option<render::Renderer>,
    /// Window scale factor, to map physical cursor coords to canvas space.
    scale: f64,
    /// Last cursor position in canvas (skin) coordinates.
    cursor: (f32, f32),
    /// Button currently held down, if any.
    pressed: Option<Action>,
}

impl App {
    fn new(skin: Skin) -> Self {
        Self {
            skin,
            window: None,
            renderer: None,
            scale: 1.0,
            cursor: (0.0, 0.0),
            pressed: None,
        }
    }

    /// Recompute the frame and submit it.
    fn redraw(&mut self) {
        if let Some(r) = self.renderer.as_mut() {
            let sprites = main_window::frame_sprites(&self.skin, self.pressed);
            r.render(&sprites);
        }
    }

    /// Handle a completed click (press + release on the same button).
    fn activate(&mut self, action: Action, event_loop: &ActiveEventLoop) {
        match action {
            Action::Close => {
                tracing::info!("close clicked");
                event_loop.exit();
            }
            Action::Minimize => {
                if let Some(w) = &self.window {
                    w.set_minimized(true);
                }
            }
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
            }

            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let (x, y) = self.cursor;
                if let Some(action) = main_window::hit_test(x, y) {
                    self.pressed = Some(action);
                    if let Some(w) = &self.window {
                        w.request_redraw();
                    }
                } else if y < TITLEBAR_H {
                    // Drag the window from the title bar (Wayland-friendly).
                    if let Some(w) = &self.window {
                        let _ = w.drag_window();
                    }
                }
            }

            WindowEvent::MouseInput {
                state: ElementState::Released,
                button: MouseButton::Left,
                ..
            } => {
                if let Some(action) = self.pressed.take() {
                    let (x, y) = self.cursor;
                    // Only fire if the release lands on the same button.
                    if main_window::hit_test(x, y) == Some(action) {
                        self.activate(action, event_loop);
                    }
                    if let Some(w) = &self.window {
                        w.request_redraw();
                    }
                }
            }

            WindowEvent::RedrawRequested => self.redraw(),

            _ => {}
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
