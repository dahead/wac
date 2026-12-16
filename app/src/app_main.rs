use crate::playlist_window;
use audio::AudioEngine;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::ActiveEventLoop;
use winit::keyboard::{Key, NamedKey};

use crate::main_window::{self, Action, CANVAS_H, CANVAS_W, Hit, TITLEBAR_H, Ui};
use crate::menu;
use crate::playlist_model::Track;
use crate::tracks::AUDIO_EXTS;
use crate::tracks::{collect_tracks, track_stub};
use crate::view::WheelNotches;
use crate::{App, MainDisplayState, MenuAction, WinKind};

impl App {
    /// Build the main window's render state from engine + grab.
    pub(crate) fn main_ui(&self) -> Ui {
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
    pub(crate) fn main_display_state(&self) -> MainDisplayState {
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
            title_color: [
                c[0] as f32 / 255.0,
                c[1] as f32 / 255.0,
                c[2] as f32 / 255.0,
                1.0,
            ],
            time_secs,
            time_negative,
            state,
            bitrate_kbps,
            sample_rate_hz,
        }
    }

    pub(crate) fn redraw_main(&mut self) {
        // Title fade-in: when the shown track title changes (new song, or its
        // tags completing), restart the fade and the marquee scroll.
        let cur_title = self
            .playlist
            .current
            .and_then(|i| self.playlist.tracks.get(i))
            .map_or("wac", |t| t.title.as_str());
        if cur_title != self.title_shown {
            self.title_shown = cur_title.to_string();
            self.title_fade = std::time::Instant::now();
            self.marquee_px = 0.0;
        }
        let title_alpha =
            (self.title_fade.elapsed().as_secs_f32() / crate::TITLE_FADE.as_secs_f32()).min(1.0);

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
            title_alpha,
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
            // Peak-hold: snap up to the bar, otherwise decay toward zero
            // (~1.7 s full-scale at the 50 ms redraw tick).
            self.viz_peaks.resize(bars.len(), 0.0);
            for (p, &b) in self.viz_peaks.iter_mut().zip(&bars) {
                *p = if b >= *p { b } else { (*p - 0.03).max(0.0) };
            }
            let scope_start = samples.len().saturating_sub(main_window::VIS_W as usize);
            main_window::visualizer_sprites(
                &mut sprites,
                self.viz_mode,
                &bars,
                &self.viz_peaks,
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

    /// Append `new` tracks to the queue without disturbing playback (classic
    /// Winamp's playlist "Add" — always enqueues, regardless of the open
    /// preference). Starts playback only if the queue was empty and idle.
    pub(crate) fn append_tracks(&mut self, new: Vec<Track>) {
        if new.is_empty() {
            return;
        }
        self.request_meta(&new);
        let was_empty = self.playlist.tracks.is_empty();
        self.playlist.tracks.extend(new);
        if was_empty && !self.engine.as_ref().is_some_and(AudioEngine::is_playing) {
            self.play_index(0);
        }
        if let Some(v) = &self.pl {
            v.request_redraw();
        }
    }

    /// Queue background tag/duration reads for tracks that still lack them.
    pub(crate) fn request_meta(&mut self, tracks: &[Track]) {
        for t in tracks {
            if t.duration.is_none() {
                self.meta.request(t.path.clone());
            }
        }
    }

    /// Add `new` tracks honoring the enqueue-vs-play preference (the open/eject
    /// action): when enqueuing, append (and start playback if the queue was
    /// empty); otherwise replace the queue and play from the top.
    pub(crate) fn add_tracks(&mut self, new: Vec<Track>) {
        if new.is_empty() {
            return;
        }
        self.request_meta(&new);
        if self.enqueue_by_default {
            let was_empty = self.playlist.tracks.is_empty();
            self.playlist.tracks.extend(new);
            if was_empty {
                self.play_index(0);
            }
        } else {
            self.playlist.clear();
            self.playlist.tracks.extend(new);
            self.play_index(0);
        }
        if let Some(v) = &self.pl {
            v.request_redraw();
        }
        if let Some(v) = &self.main {
            v.request_redraw();
        }
    }

    /// Best-effort raise/focus the main window (e.g. when a second launch
    /// forwards files in single-instance mode). A no-op under Wayland, which
    /// forbids clients from raising their own windows.
    pub(crate) fn focus_main(&self) {
        if let Some(v) = &self.main {
            v.window.focus_window();
        }
    }

    /// Handle a completed main-window button click.
    pub(crate) fn activate(&mut self, action: Action, event_loop: &ActiveEventLoop) {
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
                if let Some(files) = rfd::FileDialog::new().pick_files() {
                    let tracks: Vec<_> = files.into_iter().map(track_stub).collect();
                    self.add_tracks(tracks);
                }
            }
            Action::Minimize => {
                if let Some(v) = &self.main {
                    v.window.set_minimized(true);
                }
            }
            Action::Shade => self.toggle_shade(event_loop),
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
    pub(crate) fn handle_key(&mut self, key: &Key, event_loop: &ActiveEventLoop) {
        // While the "jump to file" search is open, all keys feed it.
        if self.jump_query.is_some() {
            self.jump_key(key);
            return;
        }
        let nudge_volume = |e: &AudioEngine, steps: f32| {
            e.set_volume(main_window::nudge_volume(e.volume(), steps))
        };
        let seek_by = |e: &AudioEngine, d: f64| {
            let dur = e.duration_secs();
            if dur > 0.0 {
                e.seek((e.position_secs() + d).clamp(0.0, dur));
            }
        };
        match key {
            Key::Character(c) => match c.as_str() {
                "d" | "D" if self.modifiers.control_key() => self.toggle_double_size(event_loop),
                "x" | "X" => self.activate(Action::Play, event_loop),
                "c" | "C" => self.activate(Action::Pause, event_loop),
                "v" | "V" => self.activate(Action::Stop, event_loop),
                "b" | "B" => self.activate(Action::Next, event_loop),
                "z" | "Z" => self.activate(Action::Previous, event_loop),
                "r" | "R" => self.repeat = !self.repeat,
                "s" | "S" => self.cycle_skin(),
                // Toggle the AVS / visualization-plugin window.
                "k" | "K" => self.toggle_vis_window(event_loop),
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
                    nudge_volume(e, 1.0);
                }
            }
            Key::Named(NamedKey::ArrowDown) => {
                if let Some(e) = &self.engine {
                    nudge_volume(e, -1.0);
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
    pub(crate) fn jump_key(&mut self, key: &Key) {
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
    pub(crate) fn jump_match(&self) -> Option<usize> {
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
    pub(crate) fn update_jump_match(&mut self) {
        if let Some(i) = self.jump_match() {
            self.playlist.select_only(i);
            self.playlist
                .ensure_visible(i, playlist_window::visible_rows(self.pl_size.1));
        }
    }

    pub(crate) fn main_event(&mut self, event_loop: &ActiveEventLoop, event: WindowEvent) {
        // An open options menu intercepts cursor/click/keyboard input.
        if self.menu.is_some() {
            match &event {
                WindowEvent::KeyboardInput { event, .. }
                    if event.state == ElementState::Pressed =>
                {
                    match &event.logical_key {
                        Key::Named(NamedKey::ArrowUp) => {
                            if let Some(m) = self.menu.as_mut() {
                                m.move_sel(-1);
                            }
                        }
                        Key::Named(NamedKey::ArrowDown) => {
                            if let Some(m) = self.menu.as_mut() {
                                m.move_sel(1);
                            }
                        }
                        Key::Named(NamedKey::Enter) => {
                            let action = self.menu.as_ref().and_then(menu::Menu::selected_action);
                            self.menu = None;
                            if let Some(a) = action {
                                self.invoke(a, event_loop);
                            }
                        }
                        Key::Named(NamedKey::Escape) => self.menu = None,
                        _ => {}
                    }
                    self.redraw_main();
                    return;
                }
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
                            Cb::D => self.toggle_double_size(event_loop),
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
                                self.toggle_shade(event_loop);
                                self.redraw_main();
                            } else {
                                self.arm_titlebar_drag(id);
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
            // The wheel over the volume or balance slider moves it: away from
            // the user is louder / further right. Touchpads move it in
            // fractions of a step.
            WindowEvent::MouseWheel { delta, .. } => {
                let (x, y) = self.main.as_ref().map_or((0.0, 0.0), |v| v.cursor);
                let hit = if self.shaded {
                    None
                } else {
                    main_window::hit_test(x, y)
                };
                let steps = WheelNotches::vertical(delta).fraction();
                match hit {
                    Some(Hit::Volume) => {
                        if let Some(e) = &self.engine {
                            e.set_volume(main_window::nudge_volume(e.volume(), steps));
                        }
                        self.redraw_main();
                    }
                    Some(Hit::Balance) => {
                        self.set_balance(main_window::nudge_balance(self.balance, steps));
                        self.redraw_main();
                    }
                    _ => {}
                }
            }
            WindowEvent::RedrawRequested => self.redraw_main(),
            _ => {}
        }
    }
    /// Open the main options menu at `(x, y)`.
    pub(crate) fn open_menu(&mut self, x: f32, y: f32) {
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
                "Vis Presets",
                MenuAction::VisPresets,
                !self.vis_host.is_empty(),
            ),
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
    pub(crate) fn playlist_flyout(
        &mut self,
        b: playlist_window::PlButton,
        i: usize,
        event_loop: &ActiveEventLoop,
    ) {
        use crate::playlist_window::PlButton as B;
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
    pub(crate) fn invoke(&mut self, action: MenuAction, event_loop: &ActiveEventLoop) {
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
                    let tracks: Vec<_> = files.into_iter().map(track_stub).collect();
                    self.append_tracks(tracks);
                }
            }
            MenuAction::AddDir => {
                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                    self.append_tracks(collect_tracks(&[d]));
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
            MenuAction::VisPresets => {
                // The picker can't fit as a flyout in the 116px main window;
                // open/focus the vis window with its own picker showing.
                if self.vis_window.is_none() {
                    self.toggle_vis_window(event_loop);
                }
                if let Some(w) = &self.vis_window {
                    w.focus_window();
                }
                self.vis_input(vis_api::VisInput::TogglePicker);
            }
            MenuAction::NextSkin => self.cycle_skin(),
            MenuAction::Shade => self.toggle_shade(event_loop),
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
}
