use winit::dpi::PhysicalPosition;
use winit::event_loop::ActiveEventLoop;
use winit::window::WindowId;

use crate::dock;
use crate::prefs_window;
use crate::settings_window;
use crate::view::is_wayland;
use crate::view::{
    DOCK_TOLERANCE, FIRST_RUN_EQ_POS, FIRST_RUN_MAIN_POS, FIRST_RUN_PL_POS, View,
    positioning_supported, view_rect,
};
use crate::{App, Drag, WinKind};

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

/// Physical-pixel distance the cursor must travel after a titlebar press before
/// it's treated as a window drag (below this, it stays a click — so a fast
/// double-click toggles shade without ever entering the OS modal move loop).
const DRAG_THRESHOLD: f64 = 5.0;

impl App {
    /// The open window with the given id, if any.
    pub(crate) fn view_by_id(&self, id: WindowId) -> Option<&View> {
        [&self.main, &self.eq, &self.pl, &self.prefs, &self.settings]
            .into_iter()
            .flatten()
            .find(|v| v.window.id() == id)
    }

    /// Begin a titlebar interaction. On positioning platforms, *arm* a pending
    /// drag — it only becomes a real OS drag once the cursor moves past
    /// [`DRAG_THRESHOLD`] (see [`App::promote_pending_drag`]), so a click that
    /// turns out to be a double-click (shade toggle) never enters the OS modal
    /// move loop. On Wayland there's no client positioning, so hand straight to
    /// the compositor's interactive move.
    pub(crate) fn arm_titlebar_drag(&mut self, id: WindowId) {
        if positioning_supported() {
            if let Some(v) = self.view_by_id(id) {
                let p = v.cursor_phys;
                self.pending_drag = Some((id, [p.0, p.1]));
            }
        } else if let Some(v) = self.view_by_id(id) {
            let _ = v.window.drag_window();
        }
    }

    /// While a titlebar press is armed, promote it to a real OS drag once the
    /// cursor moves past [`DRAG_THRESHOLD`]. Returns `true` if the `CursorMoved`
    /// belongs to the arming machinery and the caller should stop processing it
    /// (a titlebar press grabs nothing else, so swallowing it is safe).
    pub(crate) fn promote_pending_drag(
        &mut self,
        id: WindowId,
        pos: PhysicalPosition<f64>,
    ) -> bool {
        let Some((pid, press)) = self.pending_drag else {
            return false;
        };
        if pid != id {
            return false;
        }
        let (dx, dy) = (pos.x - press[0], pos.y - press[1]);
        if dx * dx + dy * dy < DRAG_THRESHOLD * DRAG_THRESHOLD {
            return true; // still within the click threshold — keep waiting
        }
        self.pending_drag = None;
        let Some(v) = self.view_by_id(id) else {
            return true;
        };
        // Clone the window handle so the `&self` borrow ends before we mutate
        // `self.drag` / query the docked group below.
        let win = v.window.clone();
        let start = win.outer_position().ok().map(|p| [p.x, p.y]);
        let _ = win.drag_window();
        if let Some(start) = start {
            let group = self.docked_group(id);
            self.drag = Some(Drag { id, start, group });
        }
        true
    }

    /// The set of open windows transitively docked to `dragged` (excluding it),
    /// each with its current outer position — the rigid group that moves with
    /// it. Empty when snapping is off or the window stands alone.
    pub(crate) fn docked_group(&self, dragged: WindowId) -> Vec<(WindowId, [i32; 2])> {
        if !self.window_snap {
            return Vec::new();
        }
        let nodes: Vec<(WindowId, dock::Rect)> =
            [&self.main, &self.eq, &self.pl, &self.prefs, &self.settings]
                .into_iter()
                .flatten()
                .filter_map(|v| view_rect(v).map(|r| (v.window.id(), r)))
                .collect();
        let Some(seed) = nodes.iter().position(|(id, _)| *id == dragged) else {
            return Vec::new();
        };
        // Grow the cluster by docked adjacency until it stops changing.
        let mut in_group = vec![false; nodes.len()];
        in_group[seed] = true;
        loop {
            let mut added = false;
            for i in 0..nodes.len() {
                if in_group[i] {
                    continue;
                }
                let touches = (0..nodes.len()).any(|j| {
                    in_group[j]
                        && (dock::is_docked(nodes[i].1, nodes[j].1, DOCK_TOLERANCE)
                            || dock::is_docked(nodes[j].1, nodes[i].1, DOCK_TOLERANCE))
                });
                if touches {
                    in_group[i] = true;
                    added = true;
                }
            }
            if !added {
                break;
            }
        }
        nodes
            .iter()
            .enumerate()
            .filter(|(i, (id, _))| in_group[*i] && *id != dragged)
            .map(|(_, (id, r))| (*id, [r.x, r.y]))
            .collect()
    }

    /// Carry the dragged window's docked group along with it: move each member
    /// to its start position plus the delta the dragged window has travelled.
    /// Called per `Moved` during the OS drag — moves only *companions*, never
    /// the dragged window (the OS modal loop owns that).
    pub(crate) fn move_group_live(&mut self, new: PhysicalPosition<i32>) {
        let Some(d) = self.drag.as_ref() else {
            return;
        };
        let (dx, dy) = (new.x - d.start[0], new.y - d.start[1]);
        if dx == 0 && dy == 0 {
            return;
        }
        let moves = d.group.clone();
        for (cid, cs) in moves {
            if let Some(v) = self.view_by_id(cid) {
                v.window
                    .set_outer_position(PhysicalPosition::new(cs[0] + dx, cs[1] + dy));
            }
        }
    }

    /// Finish an OS window drag (winit synthesizes the button-up at
    /// `WM_EXITSIZEMOVE`). A docked group was carried live, so there's nothing
    /// more to do for it; a window dragged **alone** magnetically snaps to the
    /// other windows' edges here. No-op when the released window isn't the one
    /// that was dragging.
    pub(crate) fn finish_drag(&mut self, id: WindowId) {
        let Some(d) = self.drag.as_ref() else {
            return;
        };
        if d.id != id {
            return;
        }
        let alone = d.group.is_empty();
        self.drag = None;
        if alone && self.window_snap {
            let pos = self
                .view_by_id(id)
                .and_then(|v| v.window.outer_position().ok());
            if let Some(pos) = pos {
                self.snap_secondary(id, pos);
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
