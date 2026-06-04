use winit::dpi::LogicalSize;
use audio::AudioEngine;
use winit::event::{ElementState, MouseButton, WindowEvent};

use crate::eq_window;
use crate::eqf;
use crate::main_window::{CANVAS_W, CANVAS_H};
use crate::menu;
use crate::shots::eq_graph_colors_f32;
use crate::App;
use crate::{EQ_PRESET_LOAD, EQ_PRESET_SAVE};

impl App {
    /// Build the EQ window's render state from engine eq settings + grab.
    pub(crate) fn eq_ui(&self) -> eq_window::Ui {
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

    pub(crate) fn redraw_eq(&mut self) {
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
    pub(crate) fn toggle_eq_shade(&mut self) {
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
    pub(crate) fn open_eq_presets(&mut self) {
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
    pub(crate) fn eq_preset_action(&mut self, action: usize) {
        match action {
            EQ_PRESET_LOAD => self.load_eq_preset_file(),
            EQ_PRESET_SAVE => self.save_eq_preset_file(),
            i => self.apply_eq_preset(i),
        }
    }

    /// Apply EQ preset `i` to the engine (band gains, clamped to range).
    pub(crate) fn apply_eq_preset(&mut self, i: usize) {
        if let (Some(e), Some((_, gains))) = (&self.engine, eq_window::PRESET_TABLE.get(i)) {
            for (band, &g) in gains.iter().enumerate() {
                e.set_eq_band(band, g.clamp(-eq_window::GAIN_RANGE, eq_window::GAIN_RANGE));
            }
        }
    }

    /// Apply EQ band gains + preamp (dB), each clamped to the slider range.
    pub(crate) fn apply_eq_gains(&self, preamp_db: f32, gains_db: &[f32; 10]) {
        let Some(e) = &self.engine else { return };
        let clamp = |g: f32| g.clamp(-eq_window::GAIN_RANGE, eq_window::GAIN_RANGE);
        e.set_eq_preamp(clamp(preamp_db));
        for (band, &g) in gains_db.iter().enumerate() {
            e.set_eq_band(band, clamp(g));
        }
    }

    /// Load a `.EQF` preset chosen via a file dialog into the engine.
    pub(crate) fn load_eq_preset_file(&mut self) {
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
    pub(crate) fn save_eq_preset_file(&mut self) {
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
    pub(crate) fn set_eq_slider(&self, i: usize, db: f32) {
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
    pub(crate) fn draw_eq_graph(&self, x: f32, y: f32) {
        let band = eq_window::graph_band_from_x(x);
        if let Some(e) = &self.engine {
            e.set_eq_band(band, eq_window::graph_gain_from_y(y));
        }
    }

    pub(crate) fn eq_event(&mut self, event: WindowEvent) {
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
}
