use audio::AudioEngine;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::ActiveEventLoop;

use crate::App;
use crate::WinKind;
use crate::main_window;
use crate::settings_window;

impl App {
    pub(crate) fn redraw_settings(&mut self) {
        let viz = match self.viz_mode {
            main_window::VizMode::Spectrum => "SPECTRUM",
            main_window::VizMode::Scope => "SCOPE",
            main_window::VizMode::Off => "OFF",
        };
        let skin_name = self
            .skin_path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("?");
        let rg_label = match self.engine.as_ref().map_or(0, AudioEngine::replaygain_mode) {
            1 => "TRACK",
            2 => "ALBUM",
            _ => "OFF",
        };
        // The OUTPUT row shows the selection by the name the picker offered it
        // under, marked when the engine is not actually on it.
        let ui = settings_window::Ui {
            volume: self.engine.as_ref().map_or(1.0, AudioEngine::volume),
            eq_on: self.engine.as_ref().is_some_and(AudioEngine::eq_enabled),
            replaygain: rg_label,
            replaygain_preamp: self
                .engine
                .as_ref()
                .map_or(0.0, AudioEngine::replaygain_preamp),
            clip_guard: self.engine.as_ref().is_some_and(AudioEngine::clip_guard),
            dither: self.engine.as_ref().is_some_and(AudioEngine::dither),
            shuffle: self.shuffle,
            repeat: self.repeat,
            viz,
            vis_plugin: self
                .vis_host
                .active_name()
                .map_or("NONE", crate::vis_host::short_name),
            remaining: self.show_remaining,
            double_size: self.double_size,
            crossfade_secs: self
                .engine
                .as_ref()
                .map_or(0.0, AudioEngine::crossfade_secs),
            crossfade_manual_secs: self
                .engine
                .as_ref()
                .map_or(0.0, AudioEngine::crossfade_manual_secs),
            fade_in_secs: self.engine.as_ref().map_or(0.0, AudioEngine::fade_in_secs),
            fade_out_stop_secs: self
                .engine
                .as_ref()
                .map_or(0.0, AudioEngine::fade_out_stop_secs),
            fade_out_pause_secs: self
                .engine
                .as_ref()
                .map_or(0.0, AudioEngine::fade_out_pause_secs),
            output_buffer_ms: self
                .engine
                .as_ref()
                .map_or(500, AudioEngine::output_buffer_ms),
            output_device: &self.output_label,
            // "Open" means the engine is on the device that was selected. An
            // engine playing something else — the default, after the chosen
            // device was refused — is exactly the case the marker is for.
            output_open: self
                .engine
                .as_ref()
                .is_some_and(|e| e.active_output_device() == self.output_device.as_deref()),
            exclusive: self.exclusive_output,
            title_format: crate::tracks::title_format_name(crate::tracks::title_format()),
            window_snap: self.window_snap,
            enqueue_by_default: self.enqueue_by_default,
            follow_source_rate: self.follow_source_rate,
            single_instance: self.single_instance,
            skin: skin_name,
        };
        let sprites = settings_window::frame_sprites(&ui);
        if let Some(v) = self.settings.as_mut() {
            v.render(&sprites);
        }
    }

    /// Apply a settings-panel action, then repaint affected windows.
    pub(crate) fn apply_setting(
        &mut self,
        action: settings_window::Action,
        event_loop: &ActiveEventLoop,
    ) {
        use settings_window::Action as A;
        match action {
            A::VolumeDown | A::VolumeUp => {
                if let Some(e) = &self.engine {
                    let d = if matches!(action, A::VolumeUp) {
                        0.05
                    } else {
                        -0.05
                    };
                    e.set_volume((e.volume() + d).clamp(0.0, 1.0));
                }
                self.redraw_main();
            }
            A::ToggleEq => {
                if let Some(e) = &self.engine {
                    e.set_eq_enabled(!e.eq_enabled());
                }
                self.redraw_eq();
            }
            A::CycleReplayGain => {
                if let Some(e) = &self.engine {
                    e.set_replaygain_mode((e.replaygain_mode() + 1) % 3);
                }
                self.redraw_settings();
            }
            A::ReplayGainPreampDown | A::ReplayGainPreampUp => {
                if let Some(e) = &self.engine {
                    let d = if matches!(action, A::ReplayGainPreampUp) {
                        0.5
                    } else {
                        -0.5
                    };
                    e.set_replaygain_preamp((e.replaygain_preamp() + d).clamp(-12.0, 12.0));
                }
                self.redraw_settings();
            }
            A::ToggleClipGuard => {
                if let Some(e) = &self.engine {
                    e.set_clip_guard(!e.clip_guard());
                }
                self.redraw_settings();
            }
            A::ToggleDither => {
                if let Some(e) = &self.engine {
                    e.set_dither(!e.dither());
                }
                self.redraw_settings();
            }
            A::CrossfadeDown | A::CrossfadeUp => {
                if let Some(e) = &self.engine {
                    let d = if matches!(action, A::CrossfadeUp) {
                        0.5
                    } else {
                        -0.5
                    };
                    e.set_crossfade_secs((e.crossfade_secs() + d).clamp(0.0, 12.0));
                }
                self.redraw_settings();
            }
            A::CrossfadeManualDown | A::CrossfadeManualUp => {
                if let Some(e) = &self.engine {
                    let d = if matches!(action, A::CrossfadeManualUp) {
                        0.5
                    } else {
                        -0.5
                    };
                    e.set_crossfade_manual_secs((e.crossfade_manual_secs() + d).clamp(0.0, 12.0));
                }
                self.redraw_settings();
            }
            A::FadeInDown | A::FadeInUp => {
                if let Some(e) = &self.engine {
                    let d = if matches!(action, A::FadeInUp) {
                        0.1
                    } else {
                        -0.1
                    };
                    e.set_fade_in_secs((e.fade_in_secs() + d).clamp(0.0, 6.0));
                }
                self.redraw_settings();
            }
            A::FadeOutStopDown | A::FadeOutStopUp => {
                if let Some(e) = &self.engine {
                    let d = if matches!(action, A::FadeOutStopUp) {
                        0.1
                    } else {
                        -0.1
                    };
                    e.set_fade_out_stop_secs((e.fade_out_stop_secs() + d).clamp(0.0, 6.0));
                }
                self.redraw_settings();
            }
            A::FadeOutPauseDown | A::FadeOutPauseUp => {
                if let Some(e) = &self.engine {
                    let d = if matches!(action, A::FadeOutPauseUp) {
                        0.1
                    } else {
                        -0.1
                    };
                    e.set_fade_out_pause_secs((e.fade_out_pause_secs() + d).clamp(0.0, 6.0));
                }
                self.redraw_settings();
            }
            A::BufferDown | A::BufferUp => {
                if let Some(e) = &self.engine {
                    let cur = e.output_buffer_ms() as i32;
                    let d = if matches!(action, A::BufferUp) {
                        50
                    } else {
                        -50
                    };
                    e.set_output_buffer_ms((cur + d).clamp(50, 2000) as u32);
                }
                self.redraw_settings();
            }
            A::OutputPrev | A::OutputNext => {
                let ids = AudioEngine::output_devices(self.exclusive_output);
                let opts = device_options(&ids);
                // The panel's own selection, not whatever the engine managed to
                // open: a device that refused to open must still be the place
                // the next step starts from, or the picker cannot be walked
                // back off it.
                let next = step_device(
                    &opts,
                    self.output_device.as_deref(),
                    matches!(action, A::OutputNext),
                );
                self.set_output_device(next);
                self.redraw_settings();
            }
            A::ToggleExclusive => {
                self.exclusive_output = !self.exclusive_output;
                // The picker's contents change, so the cached list is stale.
                AudioEngine::forget_output_devices();
                self.redraw_settings();
            }
            A::CycleTitleFmt => {
                let next = (crate::tracks::title_format() + 1) % crate::tracks::TITLE_FORMATS;
                self.apply_title_format(next);
                self.redraw_settings();
            }
            A::ToggleWindowSnap => {
                self.window_snap = !self.window_snap;
                self.redraw_settings();
            }
            A::ToggleEnqueueFiles => {
                self.enqueue_by_default = !self.enqueue_by_default;
                self.redraw_settings();
            }
            A::ToggleSourceRate => {
                self.follow_source_rate = !self.follow_source_rate;
                // Taking effect now rather than at the next track: if the
                // playing file is not at the device's rate, this is the moment
                // the user asked for it to be.
                if self.follow_source_rate {
                    self.follow_current_track_rate();
                }
                self.redraw_settings();
            }
            A::ToggleSingleInstance => {
                self.single_instance = !self.single_instance;
                self.redraw_settings();
            }
            A::ToggleShuffle => {
                self.shuffle = !self.shuffle;
                self.redraw_main();
            }
            A::ToggleRepeat => {
                self.repeat = !self.repeat;
                self.redraw_main();
            }
            A::CycleViz => {
                self.viz_mode = self.viz_mode.next();
                self.redraw_main();
            }
            A::CycleVisPlugin => self.cycle_vis_plugin(event_loop),
            A::ToggleTime => {
                self.show_remaining = !self.show_remaining;
                self.redraw_main();
            }
            A::ToggleDoubleSize => self.toggle_double_size(event_loop),
            A::CycleSkin => self.cycle_skin(),
            A::OpenDsp => {
                if self.prefs.is_none() {
                    self.toggle_window(event_loop, WinKind::Prefs);
                }
            }
            A::Close => {
                self.settings = None;
                return;
            }
        }
        self.redraw_settings();
    }

    pub(crate) fn settings_event(&mut self, event_loop: &ActiveEventLoop, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => self.settings = None,
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                if let Some(v) = self.settings.as_mut() {
                    v.scale = scale_factor;
                }
            }
            WindowEvent::Resized(size) => {
                if let Some(v) = self.settings.as_mut() {
                    v.resized(size.width, size.height);
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                if let Some(v) = self.settings.as_mut() {
                    v.set_cursor(position);
                }
            }
            WindowEvent::MouseInput {
                state: ElementState::Pressed,
                button: MouseButton::Left,
                ..
            } => {
                let (x, y) = self.settings.as_ref().map_or((0.0, 0.0), |v| v.cursor);
                match settings_window::hit_test(x, y) {
                    Some(action) => self.apply_setting(action, event_loop),
                    None => {
                        if y < 16.0
                            && let Some(id) = self.settings.as_ref().map(|v| v.window.id())
                        {
                            self.arm_titlebar_drag(id);
                        }
                    }
                }
            }
            WindowEvent::RedrawRequested => self.redraw_settings(),
            _ => {}
        }
    }
}

/// The name to show for a selected device.
///
/// Resolved once, when the selection changes, rather than on every redraw: on
/// Linux the list comes from the sound server, and a round trip per frame to
/// re-derive a string the user just chose would be paid on the UI thread.
///
/// A device that is no longer in the list keeps its id as its name. That is
/// deliberate — "sink:alsa_output.usb-…" is ugly, but it says which device the
/// config is still pointing at, which is what someone looking at a row marked
/// (BUSY) needs to know.
pub(crate) fn device_label(id: Option<&str>, exclusive: bool) -> String {
    let Some(id) = id else {
        return "SYSTEM DEFAULT".to_string();
    };
    AudioEngine::output_devices(exclusive)
        .into_iter()
        .find(|d| d.id == id)
        .map_or_else(|| id.to_string(), |d| d.description)
}

/// The picker's options, in order: the system default first, then every device
/// the host offers. Separate from the click handler so the stepping below can
/// be tested without a window or a sound card.
fn device_options(devices: &[audio::OutputDevice]) -> Vec<Option<String>> {
    let mut opts: Vec<Option<String>> = vec![None];
    opts.extend(devices.iter().map(|d| Some(d.id.clone())));
    opts
}

/// One step through `opts` from `cur`, wrapping. Both directions, because the
/// list runs to a few dozen entries on a machine with several cards and one-way
/// cycling through that to reach the entry above is unusable.
///
/// A `cur` that is not in `opts` — a device named in the config that is no
/// longer there — steps to the system default rather than sticking, so the
/// picker is never parked on something it cannot leave.
fn step_device(opts: &[Option<String>], cur: Option<&str>, forward: bool) -> Option<String> {
    if opts.is_empty() {
        return None;
    }
    let idx = opts.iter().position(|o| o.as_deref() == cur)?;
    let step = if forward { 1 } else { opts.len() - 1 };
    opts[(idx + step) % opts.len()].clone()
}

#[cfg(test)]
mod tests {
    use super::{device_options, step_device};
    use audio::OutputDevice;

    fn devices(ids: &[&str]) -> Vec<OutputDevice> {
        ids.iter()
            .map(|id| OutputDevice {
                id: (*id).to_string(),
                description: (*id).to_string(),
            })
            .collect()
    }

    #[test]
    fn every_entry_can_be_stepped_back_off_again() {
        // The failure this guards: one press moved the picker onto a device,
        // and no press could move it off, because the position was read from
        // an engine that the failed device had taken down. Walking the whole
        // list forwards and immediately back must land where it started —
        // from every entry, including the ones that would never open.
        let ds = devices(&["alsa:null", "alsa:lavrate", "alsa:pulse"]);
        let opts = device_options(&ds);
        for start in &opts {
            let fwd = step_device(&opts, start.as_deref(), true);
            let back = step_device(&opts, fwd.as_deref(), false);
            assert_eq!(&back, start, "stepping forward then back from {start:?}");
        }
    }

    #[test]
    fn the_list_wraps_in_both_directions() {
        let ds = devices(&["a", "b"]);
        let opts = device_options(&ds);
        // Backwards off the system default reaches the last device...
        assert_eq!(step_device(&opts, None, false).as_deref(), Some("b"));
        // ...and forwards off the last device comes back to it.
        assert_eq!(step_device(&opts, Some("b"), true), None);
    }

    #[test]
    fn a_device_that_is_gone_steps_to_the_system_default() {
        // A config naming a DAC that has since been unplugged. Anything but a
        // reachable entry here would freeze the picker again.
        let ds = devices(&["a"]);
        let opts = device_options(&ds);
        assert_eq!(step_device(&opts, Some("unplugged-dac"), true), None);
        assert_eq!(step_device(&opts, Some("unplugged-dac"), false), None);
    }
}
