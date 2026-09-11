//! Persisted player state: `~/.config/wac/config.toml` (`%APPDATA%\wac\config.toml`
//! on Windows).
//!
//! Saved on exit and restored on launch (CLI arguments take precedence for the
//! skin and playlist).

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

/// Saved state for one DSP plugin (matched back to a plugin by `name`).
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct DspPluginState {
    pub name: String,
    pub enabled: bool,
    /// Parameter values, in the plugin's `params()` order.
    pub params: Vec<f32>,
}

/// On-disk player configuration.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Config {
    pub volume: f32,
    /// Stereo balance in [-1, 1] (0 = centered).
    pub balance: f32,
    pub eq_enabled: bool,
    /// Auto-load a per-track EQ preset (clutter `AUTO`).
    pub eq_auto: bool,
    pub eq_preamp: f32,
    pub eq_gains: Vec<f32>,
    /// ReplayGain mode: 0 = off, 1 = track gain, 2 = album gain.
    pub replaygain_mode: u8,
    /// ReplayGain preamp in dB.
    pub replaygain_preamp: f32,
    /// Clamp the output to [-1, 1] before it reaches the device. On by default;
    /// off passes the samples through exactly as produced.
    pub clip_guard: bool,
    /// Add TPDF dither before quantizing to an integer sample format. On by
    /// default, and silent on a device that takes floats (most of them).
    pub dither: bool,
    /// Crossfade length between tracks in seconds (0 = disabled ⇒ gapless).
    pub crossfade_secs: f64,
    /// Manual-skip crossfade length in seconds (0 = hard-cut + fade-in),
    /// independent of `crossfade_secs`.
    pub crossfade_manual_secs: f64,
    /// Output buffer depth in milliseconds (lower = less latency, more underruns).
    pub output_buffer_ms: u32,
    /// Selected output device (`None` = system default; an id that is no longer
    /// there falls back). On Linux a sound-server sink is stored as
    /// `sink:<name>`, elsewhere it is the host's own device id.
    pub output_device: Option<String>,
    /// Also offer the raw sound cards, for bit-perfect output that bypasses the
    /// sound server (Linux; ignored elsewhere, where the host already lists the
    /// real devices).
    pub exclusive_output: bool,
    /// Display-title format preset index (see `tracks::format_title`).
    pub title_format: u8,
    /// Default EQ preset applied on launch and as the AUTO per-track fallback:
    /// 11 values `[preamp, band0..band9]` in dB. `None` = no default.
    pub eq_default_preset: Option<Vec<f32>>,
    /// Whole-output fade lengths in seconds (0 = instant): on play start, on
    /// stop, and on pause.
    pub fade_in_secs: f64,
    pub fade_out_stop_secs: f64,
    pub fade_out_pause_secs: f64,
    /// Visualizer mode: 0 = spectrum, 1 = scope, 2 = off.
    pub viz_mode: u8,
    /// Last-used AVS preset filename (e.g. `04-spiral-beat.avs`), reloaded when
    /// the visualization window opens. `None` = load the first available.
    pub vis_preset: Option<String>,
    /// Active visualization plugin, by its full `VisPlugin::name()`. `None` =
    /// the first loaded (alphabetically-first library).
    pub vis_plugin: Option<String>,
    pub shuffle: bool,
    pub repeat: bool,
    /// Playlist window size in skin pixels (≥ 275×116).
    pub pl_width: f32,
    pub pl_height: f32,
    /// "Double size" mode: render every window at 2×.
    pub double_size: bool,
    /// Keep the windows above others (clutter-bar `A`).
    pub always_on_top: bool,
    /// Magnetically snap/dock windows together when dragging (Win/macOS/X11).
    pub window_snap: bool,
    /// When adding files, append to the queue instead of replacing + playing.
    pub enqueue_by_default: bool,
    /// Reopen the output device at each track's own sample rate, instead of
    /// resampling to whatever the device defaults to. Off by default: it costs
    /// a stream reopen — and a gap, with gapless and crossfade broken across it
    /// — whenever consecutive tracks differ, and buys nothing on a device that
    /// is shared with a sound server that will resample it back anyway.
    pub follow_source_rate: bool,
    /// Single-instance mode: a second launch forwards its files to the running
    /// instance and exits, instead of opening a new window (Winamp's "allow only
    /// one instance"). Default on.
    pub single_instance: bool,
    /// Which secondary windows were open at exit, restored on launch. Defaults
    /// reproduce Winamp's first-run layout: main + EQ + playlist shown, the DSP
    /// plugins panel and settings panel hidden.
    pub show_eq: bool,
    pub show_pl: bool,
    pub show_prefs: bool,
    pub show_settings: bool,
    /// Each window's last outer position in physical pixels `[x, y]`. Restored on
    /// launch on platforms that allow absolute positioning (Windows, macOS,
    /// Linux/X11); ignored under Wayland, which forbids it. `None` until first
    /// saved (first run uses a stacked Winamp-style default).
    pub main_pos: Option<[i32; 2]>,
    pub eq_pos: Option<[i32; 2]>,
    pub pl_pos: Option<[i32; 2]>,
    pub prefs_pos: Option<[i32; 2]>,
    pub settings_pos: Option<[i32; 2]>,
    /// DSP plugin chain state (order, enabled, parameters), restored on launch.
    pub dsp: Vec<DspPluginState>,
    pub skin: Option<String>,
    /// Playlist track paths.
    pub tracks: Vec<String>,
    pub current: Option<usize>,
    /// Playback position (seconds) within the current track, to resume on launch.
    pub position_secs: f64,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            volume: 1.0,
            balance: 0.0,
            eq_enabled: false,
            eq_auto: false,
            eq_preamp: 0.0,
            eq_gains: vec![0.0; 10],
            replaygain_mode: 0,
            replaygain_preamp: 0.0,
            clip_guard: true,
            dither: true,
            crossfade_secs: 2.0,
            crossfade_manual_secs: 0.0,
            output_buffer_ms: 500,
            output_device: None,
            exclusive_output: false,
            title_format: 0,
            eq_default_preset: None,
            fade_in_secs: 0.5,
            fade_out_stop_secs: 1.0,
            fade_out_pause_secs: 0.2,
            viz_mode: 0,
            vis_preset: None,
            vis_plugin: None,
            shuffle: false,
            repeat: false,
            pl_width: 275.0,
            pl_height: 116.0,
            double_size: false,
            always_on_top: false,
            window_snap: true,
            enqueue_by_default: false,
            follow_source_rate: false,
            single_instance: true,
            show_eq: true,
            show_pl: true,
            show_prefs: false,
            show_settings: false,
            main_pos: None,
            eq_pos: None,
            pl_pos: None,
            prefs_pos: None,
            settings_pos: None,
            dsp: Vec::new(),
            skin: None,
            tracks: Vec::new(),
            current: None,
            position_secs: 0.0,
        }
    }
}

impl Config {
    /// Path to the config file.
    pub fn path() -> PathBuf {
        config_dir().join("config.toml")
    }

    /// Load the config, or defaults if missing/unparseable.
    pub fn load() -> Self {
        std::fs::read_to_string(Self::path())
            .ok()
            .and_then(|s| toml::from_str(&s).ok())
            .unwrap_or_default()
    }

    /// Write the config (best-effort; errors are logged).
    pub fn save(&self) {
        let path = Self::path();
        if let Some(parent) = path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        match toml::to_string_pretty(self) {
            Ok(s) => {
                if let Err(e) = std::fs::write(&path, s) {
                    tracing::warn!(path = %path.display(), error = %e, "failed to save config");
                }
            }
            Err(e) => tracing::warn!(error = %e, "failed to serialize config"),
        }
    }
}

/// The per-user config directory: `%APPDATA%\wac` on Windows, else
/// `$XDG_CONFIG_HOME/wac` (falling back to `$HOME/.config/wac`).
#[cfg(windows)]
pub(crate) fn config_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("wac")
}

#[cfg(not(windows))]
pub(crate) fn config_dir() -> PathBuf {
    std::env::var_os("XDG_CONFIG_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
        .unwrap_or_else(|| PathBuf::from(".config"))
        .join("wac")
}

/// Directory holding per-track AUTO EQ presets (`<file-stem>.eqf`), under the
/// per-user config dir. Created on demand by the caller.
pub fn eq_presets_dir() -> PathBuf {
    config_dir().join("eq_presets")
}

#[cfg(test)]
mod tests {
    use super::{Config, DspPluginState};

    #[test]
    fn toml_roundtrip_preserves_state() {
        let cfg = Config {
            volume: 0.42,
            balance: -0.5,
            eq_enabled: true,
            eq_auto: false,
            eq_preamp: -3.0,
            eq_gains: vec![1.0, -2.0, 0.0, 3.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0],
            replaygain_mode: 2,
            replaygain_preamp: -3.0,
            clip_guard: false,
            dither: false,
            crossfade_secs: 3.5,
            crossfade_manual_secs: 1.5,
            output_buffer_ms: 750,
            output_device: Some("sink:alsa_output.usb-Micronas_UAC3556B-00.analog-stereo".into()),
            exclusive_output: true,
            title_format: 2,
            eq_default_preset: Some(vec![1.0; 11]),
            fade_in_secs: 0.25,
            fade_out_stop_secs: 1.5,
            fade_out_pause_secs: 0.1,
            viz_mode: 1,
            vis_preset: Some("04-spiral-beat.avs".into()),
            vis_plugin: Some("AVS (Advanced Visualization Studio)".into()),
            shuffle: true,
            repeat: false,
            pl_width: 275.0,
            pl_height: 174.0,
            double_size: true,
            always_on_top: true,
            window_snap: false,
            enqueue_by_default: true,
            follow_source_rate: true,
            single_instance: false,
            show_eq: true,
            show_pl: false,
            show_prefs: true,
            show_settings: false,
            main_pos: Some([10, 20]),
            eq_pos: None,
            pl_pos: Some([30, 40]),
            prefs_pos: None,
            settings_pos: None,
            dsp: vec![DspPluginState {
                name: "Echo".into(),
                enabled: true,
                params: vec![0.25, 0.4],
            }],
            skin: Some("skins/base-2.91.wsz".into()),
            tracks: vec!["a.mp3".into(), "b.mp3".into()],
            current: Some(1),
            position_secs: 42.5,
        };
        let text = toml::to_string_pretty(&cfg).unwrap();
        let back: Config = toml::from_str(&text).unwrap();
        assert_eq!(back.volume, 0.42);
        assert_eq!(back.balance, -0.5);
        assert!(back.eq_enabled);
        assert_eq!(back.eq_gains.len(), 10);
        assert_eq!(back.replaygain_mode, 2);
        assert_eq!(back.replaygain_preamp, -3.0);
        assert!(
            !back.clip_guard,
            "an off clip guard must survive the round trip"
        );
        assert!(!back.dither, "an off dither must survive the round trip");
        assert_eq!(back.crossfade_secs, 3.5);
        assert_eq!(back.crossfade_manual_secs, 1.5);
        assert_eq!(back.output_buffer_ms, 750);
        assert_eq!(
            back.output_device.as_deref(),
            Some("sink:alsa_output.usb-Micronas_UAC3556B-00.analog-stereo")
        );
        assert!(back.exclusive_output);
        assert_eq!(back.title_format, 2);
        assert_eq!(back.eq_default_preset, Some(vec![1.0; 11]));
        assert_eq!(back.fade_in_secs, 0.25);
        assert_eq!(back.fade_out_stop_secs, 1.5);
        assert_eq!(back.fade_out_pause_secs, 0.1);
        assert_eq!(back.viz_mode, 1);
        assert!(back.shuffle);
        assert!(!back.repeat);
        assert_eq!(back.pl_height, 174.0);
        assert!(back.double_size);
        assert!(back.always_on_top);
        assert!(!back.window_snap);
        assert!(back.enqueue_by_default);
        assert!(
            back.follow_source_rate,
            "source-rate following must survive the round trip"
        );
        assert!(!back.single_instance);
        assert!(back.show_eq);
        assert!(!back.show_pl);
        assert!(back.show_prefs);
        assert!(!back.show_settings);
        assert_eq!(back.main_pos, Some([10, 20]));
        assert_eq!(back.eq_pos, None);
        assert_eq!(back.pl_pos, Some([30, 40]));
        assert_eq!(back.dsp.len(), 1);
        assert_eq!(back.dsp[0].name, "Echo");
        assert!(back.dsp[0].enabled);
        assert_eq!(back.dsp[0].params, vec![0.25, 0.4]);
        assert_eq!(back.tracks, vec!["a.mp3", "b.mp3"]);
        assert_eq!(back.current, Some(1));
        assert_eq!(back.position_secs, 42.5);
    }
}
