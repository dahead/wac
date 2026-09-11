use crate::pseudo_random;
use crate::tracks::track_stub;
use audio::AudioEngine;
use std::time::{Duration, Instant};
use winit::keyboard::{Key, NamedKey};
use winit::window::ResizeDirection;

use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::ActiveEventLoop;

use crate::App;
use crate::main_window::Action;
use crate::playlist_model::{Track, reindex};
use crate::playlist_window;
use crate::view::View;

impl App {
    /// Create the (resizable) playlist window at the persisted size.
    pub(crate) fn new_pl_view(&self, event_loop: &ActiveEventLoop) -> View {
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
    pub(crate) fn play_index(&mut self, i: usize) {
        if i >= self.playlist.tracks.len() {
            return;
        }
        self.playlist.current = Some(i);
        self.playlist.select_only(i);
        self.playlist
            .ensure_visible(i, playlist_window::visible_rows(self.pl_size.1));
        // Following the source rate has to happen before the load: the rate is
        // baked into the engine, so matching it means a new engine.
        if self.follow_source_rate
            && let Some(rate) = source_rate(&self.playlist.tracks[i].path)
        {
            self.reopen_at_rate(rate);
        }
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
    /// AUTO: when enabled, apply the per-track EQ preset
    /// (`<config>/eq_presets/<file-stem>.eqf`) for `path`, or the configured
    /// default preset if the track has none. No-op when AUTO is off.
    pub(crate) fn auto_apply_eq_preset(&mut self, path: &std::path::Path) {
        if !self.eq_auto {
            return;
        }
        if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
            let file = crate::config::eq_presets_dir().join(format!("{stem}.eqf"));
            if let Some(p) = std::fs::read(&file).ok().and_then(|b| crate::eqf::read(&b)) {
                self.apply_eq_gains(p.preamp_db, &p.gains_db);
                tracing::debug!(path = %file.display(), "AUTO: applied per-file EQ preset");
                return;
            }
        }
        if let Some((preamp, gains)) = self.eq_default_preset {
            self.apply_eq_gains(preamp, &gains);
            tracing::debug!("AUTO: applied default EQ preset");
        }
    }

    /// Save the playlist to an `.m3u` file chosen via a save dialog (EXTM3U).
    pub(crate) fn save_playlist(&self) {
        let Some(path) = rfd::FileDialog::new()
            .add_filter("Playlist", &["m3u", "m3u8"])
            .set_file_name("playlist.m3u")
            .save_file()
        else {
            return;
        };
        let text = crate::m3u::render(&self.playlist.tracks, &path);
        if let Err(e) = std::fs::write(&path, text) {
            tracing::warn!(path = %path.display(), error = %e, "failed to save playlist");
        }
    }

    /// Replace the playlist with tracks loaded from an `.m3u` chosen via a dialog.
    pub(crate) fn load_playlist(&mut self) {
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
        let tracks: Vec<Track> = crate::m3u::parse(&text, path.parent())
            .into_iter()
            .map(track_stub)
            .collect();
        self.request_meta(&tracks);
        self.playlist.clear();
        self.playlist.tracks = tracks;
    }

    /// Advance to the next track when the current one ends, honoring shuffle and
    /// repeat, or stop at the end of the playlist.
    pub(crate) fn advance(&mut self) {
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
    pub(crate) fn next_index(&self) -> Option<usize> {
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
    pub(crate) fn enqueue_next(&mut self) {
        let next = self.next_index();
        let mut path = next
            .and_then(|i| self.playlist.tracks.get(i))
            .map(|t| t.path.clone());
        // Gapless means the decoder flows into the queued track on the stream
        // that is already open. When the output follows the source rate, a
        // track at a different rate needs a different stream, so it is not
        // pre-queued at all: the end-of-track path reopens and starts it, with
        // the gap that implies. That is the cost of the setting, and it is why
        // it is off by default.
        if self.follow_source_rate
            && let (Some(p), Some(e)) = (path.as_deref(), self.engine.as_ref())
            && source_rate(p).is_some_and(|r| r != e.output_sample_rate())
        {
            path = None;
        }
        self.enqueued = path.is_some().then_some(next).flatten();
        if let Some(e) = &self.engine {
            e.enqueue(path.as_deref());
        }
    }

    /// Reopen at the playing track's own rate, now — used when the setting is
    /// switched on mid-track, which is the moment the user asked for it.
    pub(crate) fn follow_current_track_rate(&mut self) {
        let Some(path) = self
            .playlist
            .current
            .and_then(|i| self.playlist.tracks.get(i))
            .map(|t| t.path.clone())
        else {
            return;
        };
        if let Some(rate) = source_rate(&path) {
            self.reopen_at_rate(rate);
        }
    }
    pub(crate) fn redraw_pl(&mut self) {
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
    /// playlist is resizable, so (unlike the fixed windows) its minimum inner
    /// size is lowered to let it collapse and restored on the way back — that is
    /// [`crate::app_windows::resize_view`]'s resizable path, which also re-creates
    /// the window where the compositor refuses the size.
    pub(crate) fn toggle_pl_shade(&mut self, event_loop: &ActiveEventLoop) {
        self.pl_shaded = !self.pl_shaded;
        let (w, h) = if self.pl_shaded {
            (self.pl_size.0, playlist_window::SHADE_H)
        } else {
            self.pl_size
        };
        let level = self.window_level();
        let scale = self.ui_scale();
        // The collapsed bar is shorter than the normal floor, so the floor moves
        // with it (`resize_view` applies `min_size`, which is set here first).
        if let Some(v) = self.pl.as_mut() {
            v.min_size = Some((
                playlist_window::MIN_W,
                if self.pl_shaded {
                    playlist_window::SHADE_H
                } else {
                    playlist_window::MIN_H
                },
            ));
        }
        if crate::app_windows::resize_view(&mut self.pl, &self.skin, event_loop, w, h, scale, level)
        {
            self.forget_window_interaction();
        }
        self.redraw_pl();
    }

    /// Absolute track index under a visible-row offset, if it maps to a track.
    pub(crate) fn track_at_row(&self, row: usize) -> Option<usize> {
        let idx = self.playlist.scroll + row;
        (idx < self.playlist.tracks.len()).then_some(idx)
    }

    pub(crate) fn pl_event(&mut self, event_loop: &ActiveEventLoop, event: WindowEvent) {
        let (w, h) = self.pl_size;
        // An open flyout menu intercepts cursor/click/keyboard input.
        if let Some(open) = self.pl_menu {
            match &event {
                WindowEvent::KeyboardInput { event, .. }
                    if event.state == ElementState::Pressed =>
                {
                    use playlist_window::FLYOUT_LEN;
                    match &event.logical_key {
                        Key::Named(NamedKey::ArrowUp) => {
                            self.pl_menu_hover = Some(
                                self.pl_menu_hover
                                    .map_or(FLYOUT_LEN - 1, |i| (i + FLYOUT_LEN - 1) % FLYOUT_LEN),
                            );
                        }
                        Key::Named(NamedKey::ArrowDown) => {
                            self.pl_menu_hover =
                                Some(self.pl_menu_hover.map_or(0, |i| (i + 1) % FLYOUT_LEN));
                        }
                        Key::Named(NamedKey::Enter) => {
                            if let Some(i) = self.pl_menu_hover {
                                self.pl_menu = None;
                                self.pl_menu_hover = None;
                                self.playlist_flyout(open, i, event_loop);
                            }
                        }
                        Key::Named(NamedKey::Escape) => {
                            self.pl_menu = None;
                            self.pl_menu_hover = None;
                        }
                        _ => {}
                    }
                    self.redraw_pl();
                    return;
                }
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
                    // Ask for a frame rather than painting inline: a live
                    // drag-resize delivers a configure per frame, and the event
                    // loop coalesces the redraws into one paint per frame.
                    v.request_redraw();
                }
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
                                    self.toggle_pl_shade(event_loop);
                                } else {
                                    self.arm_titlebar_drag(id);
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
                                self.toggle_pl_shade(event_loop);
                            } else {
                                self.arm_titlebar_drag(id);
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
    pub(crate) fn reorder(&mut self, from: usize, to: usize) {
        let track = self.playlist.tracks.remove(from);
        self.playlist.tracks.insert(to, track);
        // Keep `current` pointing at the same track.
        if let Some(c) = self.playlist.current {
            self.playlist.current = Some(reindex(c, from, to));
        }
        self.playlist.select_only(to);
    }
}

/// A file's own sample rate, from its header.
///
/// Read on demand rather than cached on the playlist entry: tags are filled in
/// asynchronously by `MetaLoader`, so a freshly added track would have no rate
/// yet at the moment it starts playing — exactly when this is needed. One
/// header parse per track change, and only while the setting is on, against a
/// file that is about to be opened for decoding anyway.
fn source_rate(path: &std::path::Path) -> Option<u32> {
    audio::read_meta(path).sample_rate.filter(|r| *r > 0)
}
