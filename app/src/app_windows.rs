use winit::dpi::PhysicalPosition;
use winit::event_loop::ActiveEventLoop;
use winit::window::WindowId;

use crate::prefs_window;
use crate::settings_window;
use crate::view::{View, DOCK_TOLERANCE, FIRST_RUN_EQ_POS, FIRST_RUN_MAIN_POS, FIRST_RUN_PL_POS, positioning_supported, view_rect};
use crate::{App, WinKind};
use crate::view::is_wayland;
use crate::dock;

impl App {
    /// Current window magnification factor (2× in double-size mode, else 1×).
    pub(crate) fn ui_scale(&self) -> f64 {
        if self.double_size { 2.0 } else { 1.0 }
    }

    /// Toggle double-size mode and re-magnify every open window.
    pub(crate) fn toggle_double_size(&mut self) {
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
    /// Show/hide a secondary window (recreating it if it was closed).
    pub(crate) fn toggle_window(&mut self, event_loop: &ActiveEventLoop, kind: WinKind) {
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
    /// The winit window level for the current always-on-top state.
    pub(crate) fn window_level(&self) -> winit::window::WindowLevel {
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
    pub(crate) fn apply_always_on_top(&self) {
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
    pub(crate) fn restore_positions(&self) {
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
}

impl App {
    /// Handle a window `Moved` event for docking. Dragging the **main** window
    /// carries any flush-docked companions with it; dragging a **secondary**
    /// window magnetically snaps it to the others' edges. No-op where the
    /// platform forbids positioning (Wayland), where `Moved` is also meaningless.
    pub(crate) fn handle_dock_move(&mut self, id: WindowId, pos: PhysicalPosition<i32>) {
        if !positioning_supported() || !self.window_snap {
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
    pub(crate) fn move_docked_group(&mut self, new: PhysicalPosition<i32>) {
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
    pub(crate) fn snap_secondary(&self, id: WindowId, pos: PhysicalPosition<i32>) {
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
