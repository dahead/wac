use audio::AudioEngine;
use std::time::Instant;

use winit::event::{ElementState, MouseButton, WindowEvent};

use crate::App;
use crate::REPEAT_DELAY;
use crate::prefs_window;

impl App {
    pub(crate) fn redraw_prefs(&mut self) {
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
    pub(crate) fn close_prefs(&mut self) {
        self.prefs = None;
        self.prefs_param_held = None;
    }

    /// Begin a parameter step: apply it once and arm auto-repeat while held.
    pub(crate) fn begin_param_step(&mut self, p: usize, dir: f32) {
        self.step_param(p, dir);
        self.prefs_param_held = Some((p, dir, Instant::now() + REPEAT_DELAY));
    }

    /// Step parameter `p` of the selected plugin by `dir` (±1) × its step size.
    pub(crate) fn step_param(&mut self, p: usize, dir: f32) {
        if let (Some(plugin), Some(e)) = (self.prefs_selected, &self.engine)
            && let Some(param) = e.dsp_params(plugin).get(p)
        {
            let v = (param.value + dir * param.step).clamp(param.min, param.max);
            e.set_dsp_param(plugin, p, v);
        }
        self.redraw_prefs();
    }

    pub(crate) fn prefs_event(&mut self, event: WindowEvent) {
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
                        if let Some(id) = self.prefs.as_ref().map(|v| v.window.id()) {
                            self.arm_titlebar_drag(id);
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
}
