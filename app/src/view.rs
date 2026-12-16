use std::sync::Arc;

use skin::Skin;
use winit::dpi::{LogicalPosition, LogicalSize, PhysicalPosition};
use winit::event::MouseScrollDelta;
use winit::event_loop::ActiveEventLoop;
use winit::window::Window;

use crate::main_window::{CANVAS_H, CANVAS_W};
use crate::tracks::upload_skin_textures;

/// How far the mouse wheel turned in one event, in notches of a classic wheel.
/// Positive is a turn away from the user (scroll up), negative toward them.
/// Fractional for touchpads, which report a few pixels per event.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct WheelNotches(f32);

impl WheelNotches {
    /// Pixels a touchpad must travel to count as one notch.
    const PIXELS_PER_NOTCH: f64 = 16.0;

    /// The vertical turn of one winit wheel event; horizontal scrolling is ignored.
    pub(crate) fn vertical(delta: MouseScrollDelta) -> Self {
        Self(match delta {
            MouseScrollDelta::LineDelta(_, y) => y,
            MouseScrollDelta::PixelDelta(p) => (p.y / Self::PIXELS_PER_NOTCH) as f32,
        })
    }

    /// The turn as a fraction of notches, for controls that move continuously.
    pub(crate) fn fraction(self) -> f32 {
        self.0
    }

    /// The turn rounded to whole notches, for controls that move in steps.
    pub(crate) fn whole(self) -> i64 {
        self.0.round() as i64
    }
}

/// How close (physical px) a companion must sit to the main window's edge to be
/// considered docked to it (and so move along when the main window is dragged).
pub(crate) const DOCK_TOLERANCE: i32 = 2;

/// First-run position of the main window (logical pixels). The EQ and playlist
/// stack below it, stepped by the magnified window height — see
/// [`crate::App::restore_positions`]. Used only when there is no saved position
/// yet and the platform allows positioning.
pub(crate) const FIRST_RUN_MAIN_POS: (i32, i32) = (120, 80);

/// Whether we're running on a Wayland session. Only meaningful on Linux/BSD —
/// macOS and Windows never use Wayland. winit selects the Wayland backend when
/// `WAYLAND_DISPLAY` is set, and that backend forbids both client-set window
/// positions and always-on-top (they're compositor-owned).
pub(crate) fn is_wayland() -> bool {
    cfg!(all(unix, not(target_os = "macos"))) && std::env::var_os("WAYLAND_DISPLAY").is_some()
}

/// Whether the platform allows an app to set absolute window positions. Windows,
/// macOS and Linux/X11 do; **Wayland forbids it**, so there we don't try to save
/// or restore them.
pub(crate) fn positioning_supported() -> bool {
    !is_wayland()
}

/// A [`View`]'s on-screen rectangle in physical pixels, or `None` if the
/// platform doesn't report the position (Wayland).
pub(crate) fn view_rect(v: &View) -> Option<crate::dock::Rect> {
    let p = v.window.outer_position().ok()?;
    let s = v.window.outer_size();
    Some(crate::dock::Rect::new(
        p.x,
        p.y,
        s.width as i32,
        s.height as i32,
    ))
}

/// One on-screen window: its winit handle, wgpu renderer, scale, and cursor.
pub(crate) struct View {
    pub(crate) window: Arc<Window>,
    /// The window's title, kept so [`View::rebuilt`] can re-create it.
    title: String,
    pub(crate) renderer: render::Renderer,
    /// DPI scale factor, to map physical cursor coords to canvas space.
    pub(crate) scale: f64,
    /// User-chosen window magnification (1.0 normal, 2.0 "double size"). Folds
    /// into the physical→canvas mapping alongside `scale`.
    pub(crate) ui_scale: f64,
    /// `Some((w, h))` unscaled minimum if the window is user-resizable; `None`
    /// for fixed windows (which winit pins via matching min/max constraints).
    pub(crate) min_size: Option<(f32, f32)>,
    /// Set while a forced resize is in flight: drop the temporary `max` pin once
    /// the matching `Resized` event lands, so a later drag has no min==max pair.
    pub(crate) unpin_pending: bool,
    /// Last cursor position in canvas (skin) coordinates.
    pub(crate) cursor: (f32, f32),
    /// Last cursor position in physical pixels (window-relative), for the
    /// titlebar drag-threshold check (which works in physical px, pre-scaling).
    pub(crate) cursor_phys: (f64, f64),
    /// Cleared until the window's first frame is painted. The window is created
    /// hidden and revealed on first paint so it never flashes blank/white before
    /// the skin is composited.
    pub(crate) shown: bool,
}

impl View {
    /// Create a frameless, transparent 275×116 window with its own renderer,
    /// preloaded with the skin's textures.
    pub(crate) fn new(
        event_loop: &ActiveEventLoop,
        skin: &Skin,
        title: &str,
        ui_scale: f64,
    ) -> Self {
        Self::sized(event_loop, skin, title, CANVAS_W, CANVAS_H, None, ui_scale)
    }

    /// Like [`View::new`] but with an explicit canvas size and an optional minimum
    /// size (which, when set, makes the window resizable). `ui_scale` magnifies
    /// the on-screen window; sprites stay at canvas (skin-pixel) coordinates and
    /// the GPU stretches them to fill.
    pub(crate) fn sized(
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
            attrs = attrs
                .with_min_inner_size(LogicalSize::new(mw as f64 * ui_scale, mh as f64 * ui_scale));
        }
        let window = Arc::new(event_loop.create_window(attrs).expect("create window"));
        let scale = window.scale_factor();
        let size = window.inner_size();
        let mut renderer = render::Renderer::new(window.clone(), size.width, size.height, cw, ch);
        upload_skin_textures(&mut renderer, skin);
        window.request_redraw();
        Self {
            window,
            title: title.to_string(),
            renderer,
            scale,
            ui_scale,
            min_size: min,
            unpin_pending: false,
            cursor: (0.0, 0.0),
            cursor_phys: (0.0, 0.0),
            shown: false,
        }
    }

    /// Paint a frame and, on the first paint, reveal the (initially hidden)
    /// window so it never flashes blank before the skin is composited. A redraw
    /// is requested after reveal so backends that drop presents to a hidden
    /// surface still repaint once the window is mapped.
    pub(crate) fn render(&mut self, sprites: &[render::Sprite]) {
        self.renderer.render(sprites);
        if !self.shown {
            self.shown = true;
            self.window.set_visible(true);
            self.window.request_redraw();
        }
    }

    /// Reconfigure the surface for an OS resize, and once a forced magnification
    /// resize has landed, drop the temporary `max` pin (see `forced_resize`).
    pub(crate) fn resized(&mut self, width: u32, height: u32) {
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
    /// Returns `false` when the platform answered synchronously with a size other
    /// than the requested one — i.e. it refused. That happens on Wayland
    /// compositors that treat the geometry as theirs: winit only honors
    /// `request_inner_size` while the last xdg configure is *stateless*, and
    /// Hyprland marks every toplevel tiled, so the call silently returns the
    /// unchanged size. An async platform (X11) reports `None` and is trusted.
    pub(crate) fn forced_resize(&mut self, req: LogicalSize<f64>) -> bool {
        self.window.set_min_inner_size(Some(req));
        self.window.set_max_inner_size(Some(req));
        let want = req.to_physical::<u32>(self.scale);
        let granted = if let Some(new) = self.window.request_inner_size(req) {
            // Synchronous answer: it has already landed (or been refused), so unpin now.
            self.renderer.resize(new.width, new.height);
            self.window.set_max_inner_size(None::<LogicalSize<f64>>);
            new == want
        } else {
            // Async: unpin when the `Resized` event arrives (see `resized`).
            self.unpin_pending = true;
            true
        };
        self.window.request_redraw();
        granted
    }

    /// Map a physical cursor position into canvas (skin) coordinates.
    ///
    /// The factor comes from the **actual surface size**, not from
    /// `scale * ui_scale`: the renderer stretches the canvas to fill whatever
    /// surface the window ended up with, and that is not always the size we
    /// asked for. Wayland compositors own window geometry — Hyprland marks every
    /// toplevel tiled, which makes winit drop `request_inner_size` on the floor
    /// (see [`View::forced_resize`]) — so a window can sit at a size we never
    /// requested. Deriving the factor from the surface keeps the hit boxes on
    /// the pixels the user actually sees; on platforms that grant the request it
    /// is identical to `scale * ui_scale`.
    pub(crate) fn set_cursor(&mut self, pos: PhysicalPosition<f64>) {
        let (cw, ch) = self.renderer.canvas();
        let surface = self.window.inner_size();
        let fallback = self.scale * self.ui_scale;
        let fx = if cw > 0.0 && surface.width > 0 {
            surface.width as f64 / cw as f64
        } else {
            fallback
        };
        let fy = if ch > 0.0 && surface.height > 0 {
            surface.height as f64 / ch as f64
        } else {
            fallback
        };
        self.cursor = ((pos.x / fx) as f32, (pos.y / fy) as f32);
        self.cursor_phys = (pos.x, pos.y);
    }

    /// Re-create this window at `cw × ch` canvas pixels and `ui_scale`, keeping
    /// its title, resizability, minimum size, position and window level.
    ///
    /// This is the fallback for compositors that refuse a client-set size.
    /// Wayland hands window geometry to the compositor, and winit only honors
    /// `request_inner_size` while the last xdg configure is *stateless* —
    /// Hyprland marks every toplevel tiled, so the request is silently dropped
    /// (see [`View::forced_resize`]). A new window comes up at the size we ask
    /// for, which is the only way to change it there. SC reached the same
    /// conclusion: a new size means a new window.
    pub(crate) fn rebuilt(
        &self,
        event_loop: &ActiveEventLoop,
        skin: &Skin,
        cw: f32,
        ch: f32,
        ui_scale: f64,
        level: winit::window::WindowLevel,
    ) -> Self {
        let position = self.position();
        let v = Self::sized(
            event_loop,
            skin,
            &self.title,
            cw,
            ch,
            self.min_size,
            ui_scale,
        );
        v.window.set_window_level(level);
        if let Some(p) = position {
            v.restore_position(p);
        }
        v
    }

    pub(crate) fn request_redraw(&self) {
        self.window.request_redraw();
    }

    /// Restore a saved absolute position (physical pixels). No-op where the
    /// platform forbids positioning (Wayland).
    pub(crate) fn restore_position(&self, pos: [i32; 2]) {
        if positioning_supported() {
            self.window
                .set_outer_position(PhysicalPosition::new(pos[0], pos[1]));
        }
    }

    /// Apply a first-run default position (logical pixels, DPI-scaled by winit).
    pub(crate) fn place_default(&self, x: i32, y: i32) {
        if positioning_supported() {
            self.window.set_outer_position(LogicalPosition::new(x, y));
        }
    }

    /// Current outer position in physical pixels, for persistence. `None` if the
    /// platform doesn't report it (Wayland).
    pub(crate) fn position(&self) -> Option<[i32; 2]> {
        self.window.outer_position().ok().map(|p| [p.x, p.y])
    }
}
