//! wac — a Wayland-native, Winamp-skinned MP3 player.
//!
//! Entry point and glue: owns the event loop and the window, and (later) the
//! wiring between skin button hits and audio commands. See `ROADMAP.md`.
//!
//! Phase Facade: load a `.wsz` skin, composite the main window from its sprites,
//! and handle button presses (visible depress + emitted [`Action`]s), title-bar
//! drag, and the close button. Actions are logged for now; audio comes in Playback.

// On Windows, don't attach a console to GUI (release) builds — otherwise a cmd
// window pops up behind the player when launched from Explorer. Debug builds
// keep the console so `tracing` logs are visible during development.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod app_eq;
mod app_main;
mod app_playlist;
mod app_prefs;
mod app_settings;
mod app_windows;
mod cli;
mod config;
mod dock;
mod eq_window;
mod eqf;
mod hotkeys;
mod m3u;
mod main_window;
mod menu;
mod mpris;
mod playlist_model;
mod playlist_window;
mod prefs_window;
mod settings_window;
mod shots;
mod single_instance;
mod tracks;
mod tray;
mod view;
mod vis_host;

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use raw_window_handle::{HasDisplayHandle, HasWindowHandle};
use winit::window::{Fullscreen, Window};

use audio::{AudioEngine, DspInit};
use main_window::{CANVAS_H, CANVAS_W, Hit};
use skin::Skin;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{ElementState, MouseButton, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::keyboard::ModifiersState;
use winit::window::WindowId;

use cli::Args;
use playlist_model::{Playlist, Track};
use shots::*;
use single_instance::Role;
use tracks::*;
use view::View;

/// Custom winit events sent by background threads via the [`EventLoop`] proxy.
#[derive(Debug, Clone)]
pub(crate) enum UserEvent {
    /// Paths forwarded from a secondary single-instance launch, or an MPRIS
    /// `OpenUri` (empty = a bare "focus me" ping).
    Open(Vec<PathBuf>),
    /// A remote MPRIS command (desktop media keys, playerctl, applets).
    Mpris(mpris::MprisAction),
    /// An entry chosen in the system-tray icon's menu.
    Tray(tray::TrayAction),
}

/// Position-bar/visualizer refresh interval while playing (~20 fps).
const TICK: Duration = Duration::from_millis(50);
/// Length of the song-title fade-in after the shown title changes.
pub(crate) const TITLE_FADE: Duration = Duration::from_millis(800);

/// Minimum interval between geometry (position/size) auto-saves, so a window
/// drag's stream of `Moved` events coalesces into at most one config write per
/// window per this window. Visibility changes ignore it and flush at once.
const AUTOSAVE_THROTTLE: Duration = Duration::from_millis(500);

/// How often to poll the global-hotkey channel while idle. winit's loop doesn't
/// wake for external events, so we tick it; ~100 ms keeps media keys responsive
/// without busy-waiting.
const HOTKEY_POLL: Duration = Duration::from_millis(100);

/// Max gap between two clicks to count as a double-click.
const DOUBLE_CLICK: Duration = Duration::from_millis(400);

/// EQ presets-menu sentinel actions (above any built-in preset index).
const EQ_PRESET_LOAD: usize = usize::MAX;
const EQ_PRESET_SAVE: usize = usize::MAX - 1;
/// Save the current EQ as the per-file AUTO preset for the current track.
const EQ_PRESET_SAVE_FILE: usize = usize::MAX - 2;
/// Store the current EQ as the default preset (AUTO fallback + launch).
const EQ_PRESET_SET_DEFAULT: usize = usize::MAX - 3;

/// Owned snapshot of the main display's dynamic content, so the normal and
/// shade renders can both build a (borrowing) [`main_window::Display`] from it.
struct MainDisplayState {
    title: String,
    title_color: [f32; 4],
    time_secs: u32,
    time_negative: bool,
    state: main_window::PlayState,
    bitrate_kbps: u32,
    sample_rate_hz: u32,
}

/// Delay before a held parameter stepper starts auto-repeating, then the repeat
/// interval (key-repeat feel).
const REPEAT_DELAY: Duration = Duration::from_millis(350);
const REPEAT_INTERVAL: Duration = Duration::from_millis(90);

const DEFAULT_SKIN: &str = "skins/cyber.wsz";

/// Actions invokable from a context menu.
#[derive(Debug, Clone, Copy)]
enum MenuAction {
    Play,
    Pause,
    Stop,
    Next,
    Prev,
    AddFile,
    AddDir,
    RemoveSelected,
    CropToSelection,
    ClearPlaylist,
    SelectAll,
    SelectNone,
    InvertSelection,
    SortByTitle,
    FileInfo,
    NewList,
    SaveList,
    LoadList,
    ToggleEq,
    TogglePlaylist,
    TogglePrefs,
    ToggleSettings,
    /// Open the vis window (if closed) with its preset picker showing.
    VisPresets,
    NextSkin,
    Shade,
    Quit,
}

/// A secondary (toggleable) window.
#[derive(Debug, Clone, Copy)]
enum WinKind {
    Eq,
    Playlist,
    Prefs,
    Settings,
}
/// Cheap non-cryptographic randomness for shuffle (seeded by the clock).
fn pseudo_random() -> usize {
    use std::time::{SystemTime, UNIX_EPOCH};
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as usize)
        .unwrap_or(0)
}

/// Map a persisted visualizer-mode byte to a [`main_window::VizMode`].
fn viz_mode_from_u8(n: u8) -> main_window::VizMode {
    match n {
        1 => main_window::VizMode::Scope,
        2 => main_window::VizMode::Off,
        _ => main_window::VizMode::Spectrum,
    }
}

/// The AVS window title for a loaded preset filename (drops the `.avs` suffix).
fn vis_title(plugin: &str, preset: &str) -> String {
    let preset = preset
        .strip_suffix(".avs")
        .or_else(|| preset.strip_suffix(".milk"))
        .unwrap_or(preset);
    format!("{} — {preset}", vis_host::short_name(plugin))
}
/// Initial state handed to [`App::new`] (from CLI + saved config).
struct Startup {
    skin: Skin,
    skin_path: PathBuf,
    engine: Option<AudioEngine>,
    /// The output device the config selected, kept whether or not it opened.
    output_device: Option<String>,
    /// Raw-card (bit-perfect) entries in the picker, from the config.
    exclusive_output: bool,
    /// The settings that were pushed into `engine`, so a later rebuild after a
    /// failed open restores them rather than reverting to defaults.
    audio: AudioSettings,
    tracks: Vec<Track>,
    current: Option<usize>,
    auto_play: bool,
    viz_mode: main_window::VizMode,
    /// Last-used vis-preset filename, reloaded when the vis window opens.
    vis_preset: Option<String>,
    /// Persisted active vis plugin (by full `VisPlugin::name()`).
    vis_plugin: Option<String>,
    shuffle: bool,
    repeat: bool,
    balance: f32,
    eq_auto: bool,
    eq_default_preset: Option<(f32, [f32; 10])>,
    pl_size: (f32, f32),
    double_size: bool,
    always_on_top: bool,
    window_snap: bool,
    enqueue_by_default: bool,
    /// Reopen the device at each track's own rate (see `Config`).
    follow_source_rate: bool,
    single_instance: bool,
    /// Which secondary windows to open at launch (restored from config).
    show_eq: bool,
    show_pl: bool,
    show_prefs: bool,
    show_settings: bool,
    /// Saved per-window outer positions (physical px), restored where supported.
    main_pos: Option<[i32; 2]>,
    eq_pos: Option<[i32; 2]>,
    pl_pos: Option<[i32; 2]>,
    prefs_pos: Option<[i32; 2]>,
    settings_pos: Option<[i32; 2]>,
    /// Position (seconds) to resume the restored track at.
    position_secs: f64,
    /// MPRIS session-bus presence (Linux; `None` elsewhere or without D-Bus).
    mpris: Option<mpris::Mpris>,
    /// The system-tray icon (Linux/Windows; `None` without a tray host).
    tray: Option<tray::Tray>,
}
/// An in-progress OS window drag (Windows/macOS/X11 — Wayland can't position).
struct Drag {
    /// The window the OS is interactively moving.
    id: WindowId,
    /// Its outer position (physical px) when the drag started.
    start: [i32; 2],
    /// Other windows transitively docked to it at drag start, each with its own
    /// start position — moved rigidly alongside the dragged window so a docked
    /// stack drags "as one". Empty when the window was dragged alone.
    group: Vec<(WindowId, [i32; 2])>,
}

/// Delay before the first retry of a selected output device that would not
/// open, and the ceiling the backoff doubles up to. A device held by something
/// else is usually free again within seconds; one that is gone must not be
/// hammered.
const OUTPUT_RETRY_MIN: Duration = Duration::from_millis(500);
const OUTPUT_RETRY_MAX: Duration = Duration::from_secs(5);

/// Everything the engine carries that is not stored anywhere else.
///
/// Held in [`App`] rather than read back out of the engine, because the engine
/// is the one thing here that can fail to exist: a device that refuses to open
/// leaves none, and without this the next rebuild would have nothing to restore
/// from and every setting would silently reset.
#[derive(Debug, Clone)]
struct AudioSettings {
    volume: f32,
    eq_enabled: bool,
    eq_preamp: f32,
    eq_gains: Vec<f32>,
    rg_mode: u8,
    rg_preamp: f32,
    clip_guard: bool,
    dither: bool,
    crossfade_secs: f64,
    crossfade_manual_secs: f64,
    output_buffer_ms: u32,
    fade_in_secs: f64,
    fade_out_stop_secs: f64,
    fade_out_pause_secs: f64,
}

impl Default for AudioSettings {
    fn default() -> Self {
        Self {
            volume: 1.0,
            eq_enabled: false,
            eq_preamp: 0.0,
            eq_gains: vec![0.0; audio::EQ_BANDS],
            rg_mode: 0,
            rg_preamp: 0.0,
            clip_guard: true,
            dither: true,
            crossfade_secs: 0.0,
            crossfade_manual_secs: 0.0,
            output_buffer_ms: 500,
            fade_in_secs: 0.0,
            fade_out_stop_secs: 0.0,
            fade_out_pause_secs: 0.0,
        }
    }
}

impl AudioSettings {
    /// Read the live values out of a running engine.
    fn from_engine(e: &AudioEngine) -> Self {
        Self {
            volume: e.volume(),
            eq_enabled: e.eq_enabled(),
            eq_preamp: e.eq_preamp(),
            eq_gains: (0..audio::EQ_BANDS).map(|i| e.eq_band(i)).collect(),
            rg_mode: e.replaygain_mode(),
            rg_preamp: e.replaygain_preamp(),
            clip_guard: e.clip_guard(),
            dither: e.dither(),
            crossfade_secs: e.crossfade_secs(),
            crossfade_manual_secs: e.crossfade_manual_secs(),
            output_buffer_ms: e.output_buffer_ms(),
            fade_in_secs: e.fade_in_secs(),
            fade_out_stop_secs: e.fade_out_stop_secs(),
            fade_out_pause_secs: e.fade_out_pause_secs(),
        }
    }

    /// Push them all into a freshly-opened engine.
    fn apply(&self, e: &AudioEngine) {
        e.set_volume(self.volume);
        e.set_replaygain_mode(self.rg_mode);
        e.set_replaygain_preamp(self.rg_preamp);
        e.set_clip_guard(self.clip_guard);
        e.set_dither(self.dither);
        e.set_crossfade_secs(self.crossfade_secs);
        e.set_crossfade_manual_secs(self.crossfade_manual_secs);
        e.set_output_buffer_ms(self.output_buffer_ms);
        e.set_fade_in_secs(self.fade_in_secs);
        e.set_fade_out_stop_secs(self.fade_out_stop_secs);
        e.set_fade_out_pause_secs(self.fade_out_pause_secs);
        e.set_eq_enabled(self.eq_enabled);
        e.set_eq_preamp(self.eq_preamp);
        for (i, &g) in self.eq_gains.iter().enumerate() {
            e.set_eq_band(i, g);
        }
    }
}

struct App {
    skin: Skin,
    /// Path the current skin was loaded from (for saving + hot-swap).
    skin_path: PathBuf,
    /// Skins discovered next to the current one, for hot-swap cycling.
    skin_paths: Vec<PathBuf>,
    /// Audio output (None if the device couldn't be opened).
    engine: Option<AudioEngine>,
    /// The output device the settings panel has selected (`None` = system
    /// default). This, not the engine, is what the choice *is*: a device that
    /// refuses to open leaves no engine behind, and reading the selection off
    /// the engine then lost it — the picker froze on "system default" and
    /// could not be moved back for the rest of the session.
    output_device: Option<String>,
    /// Engine settings kept outside the engine, so a rebuild after a failed
    /// open restores them instead of starting from defaults.
    audio: AudioSettings,
    /// Earliest next attempt at a selected device that would not open, and the
    /// current backoff. `None` while the engine is healthy.
    output_retry: Option<(Instant, Duration)>,
    /// The selected device's human name, resolved once when it is chosen.
    /// Redrawing the panel must not ask the sound server — that is a round
    /// trip, on the UI thread, for a string that only changes when the user
    /// changes it.
    output_label: String,
    /// Offer the raw sound cards for bit-perfect output, alongside the sinks.
    /// Off by default: taking a card exclusively stops everything else's audio,
    /// and while the sound server holds it the entries cannot be opened at all.
    exclusive_output: bool,
    /// The playback queue.
    playlist: Playlist,
    main: Option<View>,
    eq: Option<View>,
    pl: Option<View>,
    prefs: Option<View>,
    settings: Option<View>,
    /// Main window: what the mouse is grabbing (button press or slider drag).
    main_grab: Option<Hit>,
    /// Position fraction while dragging the main position bar.
    main_scrub: f32,
    /// EQ window: slider/button currently grabbed.
    eq_grab: Option<eq_window::Hit>,
    /// EQ presets dropdown (preset index), if open.
    eq_menu: Option<menu::Menu<usize>>,
    /// Playlist window: row/control currently grabbed.
    pl_grab: Option<playlist_window::Hit>,
    /// Prefs window: row/control currently grabbed, and the selected plugin row.
    prefs_grab: Option<prefs_window::Hit>,
    prefs_selected: Option<usize>,
    /// First visible row of the (scrollable) prefs plugin list.
    prefs_scroll: usize,
    /// A held parameter stepper `(param index, direction, next-repeat time)`
    /// for auto-repeat. `None` when no stepper is held.
    prefs_param_held: Option<(usize, f32, Instant)>,
    /// Last row click (index, time) for double-click detection.
    last_click: Option<(usize, Instant)>,
    /// Latches `engine.is_finished()` so a track only auto-advances once.
    was_finished: bool,
    /// Track index queued in the engine for gapless playback (the next track).
    enqueued: Option<usize>,
    /// Last-seen engine gapless advance counter (to sync `current` on transition).
    last_advance: u64,
    /// Visualizer display mode.
    viz_mode: main_window::VizMode,
    /// FFT spectrum analyzer.
    analyzer: audio::Analyzer,
    /// Per-bar spectrum peak-hold levels (rise with the bar, decay per tick).
    viz_peaks: Vec<f32>,
    /// Song-title marquee scroll offset (pixels).
    marquee_px: f32,
    /// While dragging the title: `(cursor_x_at_grab, marquee_px_at_grab)`.
    marquee_grab: Option<(f32, f32)>,
    /// Track title last shown in the marquee (detects song changes).
    title_shown: String,
    /// When the shown title last changed; drives the title fade-in.
    title_fade: Instant,
    /// Whether the main window is collapsed to shade mode.
    shaded: bool,
    /// Whether the EQ / playlist windows are collapsed to shade mode.
    eq_shaded: bool,
    pl_shaded: bool,
    /// Last titlebar click `(window, time)`, for double-click-to-shade detection.
    last_title_click: Option<(WindowId, Instant)>,
    /// Shuffle / repeat playback toggles.
    shuffle: bool,
    repeat: bool,
    /// Stereo balance in [-1, 1] (0 = centered). Applied to the engine as pan.
    balance: f32,
    /// Auto-load a per-track EQ preset (clutter `AUTO`).
    eq_auto: bool,
    /// Default EQ preset `(preamp, [band0..9])` — the AUTO per-track fallback,
    /// settable from the EQ presets menu. `None` = no default.
    eq_default_preset: Option<(f32, [f32; 10])>,
    /// Time display shows remaining (countdown) instead of elapsed.
    show_remaining: bool,
    /// Active "jump to file" incremental search query (`Some` = jump mode).
    jump_query: Option<String>,
    /// Main-window options menu (text menu), if open.
    menu: Option<menu::Menu<MenuAction>>,
    /// Playlist flyout menu: which button is open and the hovered sub-item.
    pl_menu: Option<playlist_window::PlButton>,
    pl_menu_hover: Option<usize>,
    /// Current keyboard modifiers (for ctrl/shift-click selection in the playlist).
    modifiers: ModifiersState,
    /// Playlist window size in skin pixels (≥ MIN_W × MIN_H).
    pl_size: (f32, f32),
    /// "Double size" mode: render every window at 2× (Winamp's Ctrl+D).
    double_size: bool,
    /// Keep windows above others (clutter-bar `A`).
    always_on_top: bool,
    /// Magnetically snap/dock windows to each other when dragging (Win/macOS/X11;
    /// always a no-op on Wayland). User-toggleable.
    window_snap: bool,
    /// When opening files, append to the queue instead of replacing + playing.
    enqueue_by_default: bool,
    /// Reopen the device at each track's own sample rate (see `Config`).
    follow_source_rate: bool,
    /// Single-instance mode persisted for save-out; the listen/forward decision
    /// is made once at startup, so a runtime toggle takes effect next launch.
    single_instance: bool,
    /// Desired initial visibility of the secondary windows (from config),
    /// consumed once by [`App::resumed`] when the windows are first created.
    init_show_eq: bool,
    init_show_pl: bool,
    init_show_prefs: bool,
    init_show_settings: bool,
    /// Saved per-window positions, consumed once by [`App::resumed`].
    init_main_pos: Option<[i32; 2]>,
    init_eq_pos: Option<[i32; 2]>,
    init_pl_pos: Option<[i32; 2]>,
    init_prefs_pos: Option<[i32; 2]>,
    init_settings_pos: Option<[i32; 2]>,
    /// An armed-but-not-yet-started titlebar drag: `(window, press position in
    /// physical px)`. Set on titlebar press; promoted to a real OS drag only
    /// once the cursor moves past a threshold, so a double-click to shade never
    /// enters the OS modal move loop. Positioning platforms only.
    pending_drag: Option<(WindowId, [f64; 2])>,
    /// An in-progress OS window drag. While set, the dragged window's docked
    /// group is carried with it live (move-as-one); a lone window snaps to its
    /// neighbours when the drag ends (winit synthesizes the button-up at
    /// `WM_EXITSIZEMOVE`). See [`App::finish_drag`].
    drag: Option<Drag>,
    /// Window layout last written by the periodic auto-save (see
    /// [`App::autosave_layout`]), so a force-kill/crash keeps the latest
    /// visibility + geometry; the exit-time save only covers clean quits.
    /// `saved_show` = `[eq, pl, prefs, settings]` open; `saved_pos` =
    /// `[main, eq, pl, prefs, settings]` outer positions.
    saved_show: [bool; 4],
    saved_pos: [Option<[i32; 2]>; 5],
    saved_pl_size: (f32, f32),
    /// When the last geometry auto-save ran, for throttling.
    last_autosave: Instant,
    /// OS-wide media-key shortcuts, if the platform granted them.
    hotkeys: Option<hotkeys::Hotkeys>,
    /// MPRIS media controls (Linux session bus). Commands arrive as
    /// [`UserEvent::Mpris`]; state flows back via [`mpris::Mpris::update`].
    mpris: Option<mpris::Mpris>,
    /// The system-tray icon. Menu choices arrive as [`UserEvent::Tray`];
    /// state flows back via [`tray::Tray::update`].
    tray: Option<tray::Tray>,
    /// Loaded visualization plugins (AVS et al.). Like Winamp's vis plugins,
    /// the host feeds them audio and they render into their own window.
    vis_host: vis_host::VisHost,
    /// The visualization-plugin window (created on demand). Not a `View`: the
    /// plugin owns its rendering (e.g. via softbuffer), not wac's wgpu.
    vis_window: Option<Arc<Window>>,
    /// Next scheduled AVS frame time, so the vis window redraws at a fixed cap
    /// (~30 fps) instead of free-running — `request_redraw` every loop iteration
    /// posts an immediate repaint, and softbuffer's present (unlike wgpu's
    /// vsync) doesn't throttle, so without this it spins at ~1000 fps.
    vis_next_frame: Instant,
    /// Last-used AVS preset filename, persisted across launches.
    vis_preset: Option<String>,
    /// Builds the Winamp-shaped `VisData` fed to the active vis plugin.
    vis_analyzer: audio::VisAnalyzer,
    /// Background tag/duration reader; results are folded into the playlist
    /// from `about_to_wait` (tracks are added instantly as filename stubs).
    meta: tracks::MetaLoader,
}

impl App {
    fn new(s: Startup) -> Self {
        let mut playlist = Playlist {
            tracks: s.tracks,
            ..Playlist::default()
        };
        // Restore/select the current track; auto-play only when asked (CLI --play).
        if let Some(i) = s.current.filter(|&i| i < playlist.tracks.len()) {
            playlist.current = Some(i);
            playlist.select_only(i);
            playlist.ensure_visible(i, playlist_window::visible_rows(s.pl_size.1));
            if let Some(e) = &s.engine {
                e.load(&playlist.tracks[i].path);
                // Resume where we left off (the Seek lands after Load in the
                // decode thread's queue, so it cues the position even paused).
                if s.position_secs > 0.0 {
                    e.seek(s.position_secs);
                }
                if s.auto_play {
                    e.play();
                }
            }
        }
        let skin_paths = discover_skins(&s.skin_path);
        // Kick off background tag reads for the startup queue (CLI --play /
        // restored playlist) — tracks arrive as filename stubs.
        let mut meta = tracks::MetaLoader::new();
        for t in &playlist.tracks {
            meta.request(t.path.clone());
        }
        // Load visualization plugins (e.g. AVS) from `<config>/vis/` and from a
        // `vis/` folder next to the executable, so the portable release zip
        // (which ships `vis/avs.dll` beside `wac.exe`) works with no setup.
        let mut vis_host = vis_host::VisHost::new();
        vis_host.load_dir(&config::config_dir().join("vis"));
        if let Ok(exe) = std::env::current_exe()
            && let Some(dir) = exe.parent()
        {
            vis_host.load_dir(&dir.join("vis"));
        }
        // Restore the persisted plugin choice (default: first loaded).
        if let Some(name) = &s.vis_plugin {
            vis_host.set_active_by_name(name);
        }
        Self {
            skin: s.skin,
            skin_path: s.skin_path,
            skin_paths,
            engine: s.engine,
            output_label: crate::app_settings::device_label(
                s.output_device.as_deref(),
                s.exclusive_output,
            ),
            output_device: s.output_device,
            exclusive_output: s.exclusive_output,
            audio: s.audio,
            output_retry: None,
            playlist,
            main: None,
            eq: None,
            pl: None,
            prefs: None,
            settings: None,
            main_grab: None,
            main_scrub: 0.0,
            eq_grab: None,
            eq_menu: None,
            pl_grab: None,
            prefs_grab: None,
            prefs_selected: None,
            prefs_scroll: 0,
            prefs_param_held: None,
            last_click: None,
            was_finished: false,
            enqueued: None,
            last_advance: 0,
            viz_mode: s.viz_mode,
            analyzer: audio::Analyzer::new(),
            viz_peaks: Vec::new(),
            marquee_px: 0.0,
            marquee_grab: None,
            title_shown: String::new(),
            title_fade: Instant::now(),
            shaded: false,
            eq_shaded: false,
            pl_shaded: false,
            last_title_click: None,
            shuffle: s.shuffle,
            repeat: s.repeat,
            balance: s.balance,
            eq_auto: s.eq_auto,
            eq_default_preset: s.eq_default_preset,
            show_remaining: false,
            jump_query: None,
            menu: None,
            pl_menu: None,
            pl_menu_hover: None,
            modifiers: ModifiersState::empty(),
            pl_size: (
                s.pl_size.0.max(playlist_window::MIN_W),
                s.pl_size.1.max(playlist_window::MIN_H),
            ),
            double_size: s.double_size,
            always_on_top: s.always_on_top,
            window_snap: s.window_snap,
            enqueue_by_default: s.enqueue_by_default,
            follow_source_rate: s.follow_source_rate,
            single_instance: s.single_instance,
            init_show_eq: s.show_eq,
            init_show_pl: s.show_pl,
            init_show_prefs: s.show_prefs,
            init_show_settings: s.show_settings,
            init_main_pos: s.main_pos,
            init_eq_pos: s.eq_pos,
            init_pl_pos: s.pl_pos,
            init_prefs_pos: s.prefs_pos,
            init_settings_pos: s.settings_pos,
            pending_drag: None,
            drag: None,
            // Seed the auto-save baseline from the just-loaded config so the
            // first idle tick doesn't rewrite an unchanged layout. `saved_pl_size`
            // mirrors the clamped `pl_size` above.
            saved_show: [s.show_eq, s.show_pl, s.show_prefs, s.show_settings],
            saved_pos: [s.main_pos, s.eq_pos, s.pl_pos, s.prefs_pos, s.settings_pos],
            saved_pl_size: (
                s.pl_size.0.max(playlist_window::MIN_W),
                s.pl_size.1.max(playlist_window::MIN_H),
            ),
            last_autosave: Instant::now(),
            hotkeys: hotkeys::Hotkeys::new(),
            mpris: s.mpris,
            tray: s.tray,
            vis_host,
            vis_window: None,
            vis_next_frame: Instant::now(),
            vis_preset: s.vis_preset,
            vis_analyzer: audio::VisAnalyzer::new(),
            meta,
        }
    }

    /// Run a transport action triggered by a global media key.
    fn dispatch_hotkey(&mut self, action: hotkeys::HotkeyAction, event_loop: &ActiveEventLoop) {
        use hotkeys::HotkeyAction;
        let mapped = match action {
            // Play/pause is a single key on most keyboards: toggle by state.
            HotkeyAction::PlayPause => {
                if self.engine.as_ref().is_some_and(AudioEngine::is_playing) {
                    main_window::Action::Pause
                } else {
                    main_window::Action::Play
                }
            }
            HotkeyAction::Stop => main_window::Action::Stop,
            HotkeyAction::Next => main_window::Action::Next,
            HotkeyAction::Prev => main_window::Action::Previous,
        };
        self.activate(mapped, event_loop);
    }

    /// Run a remote MPRIS command (media keys via the compositor, playerctl,
    /// desktop applets). Transport verbs reuse the button actions; the rest
    /// talk to the engine/toggles directly.
    fn dispatch_mpris(&mut self, action: mpris::MprisAction, event_loop: &ActiveEventLoop) {
        use main_window::Action;
        use mpris::MprisAction as A;
        match action {
            A::Play => self.activate(Action::Play, event_loop),
            A::Pause => self.activate(Action::Pause, event_loop),
            A::PlayPause => {
                if self.engine.as_ref().is_some_and(AudioEngine::is_playing) {
                    self.activate(Action::Pause, event_loop);
                } else {
                    self.activate(Action::Play, event_loop);
                }
            }
            A::Stop => self.activate(Action::Stop, event_loop),
            A::Next => self.activate(Action::Next, event_loop),
            A::Prev => self.activate(Action::Previous, event_loop),
            A::SeekBy(delta) => self.seek_by(delta),
            A::SetPosition(secs) => {
                if let Some(e) = &self.engine {
                    let dur = e.duration_secs();
                    if dur > 0.0 {
                        e.seek(secs.clamp(0.0, dur));
                        self.redraw_main();
                    }
                }
            }
            A::SetVolume(v) => {
                if let Some(e) = &self.engine {
                    e.set_volume(v as f32);
                    self.redraw_main();
                }
            }
            // Route through the toggle actions so their side effects (redraw,
            // re-enqueue of the shuffled/repeated next track) stay in one place.
            A::SetShuffle(on) => {
                if self.shuffle != on {
                    self.activate(Action::Shuffle, event_loop);
                }
            }
            A::SetRepeat(on) => {
                if self.repeat != on {
                    self.activate(Action::Repeat, event_loop);
                }
            }
            A::Raise => self.focus_main(),
            A::Quit => self.activate(Action::Close, event_loop),
        }
    }

    /// Seek relative to the current position (seconds, may be negative),
    /// kept within the track. No-op without a seekable track.
    fn seek_by(&mut self, delta: f64) {
        if let Some(e) = &self.engine {
            let dur = e.duration_secs();
            if dur > 0.0 {
                e.seek((e.position_secs() + delta).clamp(0.0, dur));
                self.redraw_main();
            }
        }
    }

    /// Whether the engine is playing, paused or stopped.
    fn playback(&self) -> mpris::Playback {
        match &self.engine {
            Some(e) if e.is_playing() => mpris::Playback::Playing,
            Some(e) if e.is_finished() => mpris::Playback::Stopped,
            Some(_) => mpris::Playback::Paused,
            None => mpris::Playback::Stopped,
        }
    }

    /// Current player state as an MPRIS snapshot (pushed each `about_to_wait`;
    /// the handle diffs, so unchanged pushes cost only the clone).
    fn mpris_snapshot(&self) -> mpris::Snapshot {
        let status = self.playback();
        let position_secs = match (&self.engine, status) {
            (Some(e), mpris::Playback::Playing | mpris::Playback::Paused) => e.position_secs(),
            _ => 0.0,
        };
        let track = self
            .playlist
            .current
            .and_then(|i| self.playlist.tracks.get(i).map(|t| (i, t)))
            .map(|(index, t)| mpris::TrackMeta {
                index,
                title: t.title_tag.clone().unwrap_or_else(|| t.title.clone()),
                artist: t.artist.clone(),
                album: t.album.clone(),
                length_secs: t.duration,
                path: t.path.clone(),
            });
        mpris::Snapshot {
            status,
            track,
            position_secs,
            volume: self.engine.as_ref().map_or(1.0, |e| f64::from(e.volume())),
            shuffle: self.shuffle,
            repeat: self.repeat,
            has_tracks: !self.playlist.tracks.is_empty(),
        }
    }

    /// Current state as the tray menu and tooltip show it (pushed each
    /// `about_to_wait`; the handle diffs, so unchanged pushes cost only the
    /// build).
    fn tray_snapshot(&self) -> tray::TraySnapshot {
        let now_playing = self.playlist.current.and_then(|i| {
            self.playlist.tracks.get(i).map(|t| tray::NowPlaying {
                number: i + 1,
                title: t.title.clone(),
            })
        });
        let always_on_top = match (view::is_wayland(), self.always_on_top) {
            (true, _) => tray::AlwaysOnTop::Unavailable,
            (false, true) => tray::AlwaysOnTop::On,
            (false, false) => tray::AlwaysOnTop::Off,
        };
        let vis_plugins: Vec<String> = self.vis_host.names().map(str::to_owned).collect();
        let active_vis = self
            .vis_host
            .active_name()
            .and_then(|a| vis_plugins.iter().position(|n| n == a));
        tray::TraySnapshot {
            playback: self.playback(),
            now_playing,
            has_tracks: !self.playlist.tracks.is_empty(),
            open: tray::OpenWindows {
                playlist: self.pl.is_some(),
                equalizer: self.eq.is_some(),
                dsp: self.prefs.is_some(),
                settings: self.settings.is_some(),
                visualization: self.vis_window.is_some(),
            },
            vis_plugins,
            active_vis,
            skins: self.skin_paths.clone(),
            active_skin: self.skin_paths.iter().position(|p| *p == self.skin_path),
            time: if self.show_remaining {
                tray::TimeDisplay::Remaining
            } else {
                tray::TimeDisplay::Elapsed
            },
            always_on_top,
            double_size: self.double_size,
            repeat: self.repeat,
            shuffle: self.shuffle,
        }
    }

    /// Run a command chosen in the tray menu. Everything goes through the same
    /// paths as the buttons, keys and context menu; toggles act only when the
    /// state differs from the one asked for.
    fn dispatch_tray(&mut self, action: tray::TrayAction, event_loop: &ActiveEventLoop) {
        use main_window::Action;
        use tray::{TimeDisplay, Transport, TrayAction as T, TrayWindow};
        match action {
            T::PlayFiles => self.activate(Action::Eject, event_loop),
            T::PlayFolder => {
                if let Some(d) = rfd::FileDialog::new().pick_folder() {
                    self.add_tracks(collect_tracks(&[d]));
                }
            }
            T::Transport(t) => {
                let action = match t {
                    Transport::Previous => Action::Previous,
                    Transport::Play => Action::Play,
                    Transport::Pause => Action::Pause,
                    Transport::Stop => Action::Stop,
                    Transport::Next => Action::Next,
                };
                self.activate(action, event_loop);
            }
            T::Seek(direction) => self.seek_by(direction.seconds()),
            T::ShowWindow(window, show) => {
                let kind = match window {
                    TrayWindow::Playlist => Some(WinKind::Playlist),
                    TrayWindow::Equalizer => Some(WinKind::Eq),
                    TrayWindow::Dsp => Some(WinKind::Prefs),
                    TrayWindow::Settings => Some(WinKind::Settings),
                    TrayWindow::Visualization => None,
                };
                match kind {
                    Some(kind) => {
                        if self.window_open(kind) != show {
                            self.toggle_window(event_loop, kind);
                        }
                    }
                    None => {
                        if self.vis_window.is_some() != show {
                            self.toggle_vis_window(event_loop);
                        }
                    }
                }
            }
            T::SelectVisPlugin(name) => self.select_vis_plugin(&name, event_loop),
            T::VisPresets => self.invoke(MenuAction::VisPresets, event_loop),
            T::LoadSkin(path) => {
                if path != self.skin_path {
                    self.load_skin(path);
                }
            }
            T::SetTimeDisplay(t) => self.show_remaining = t == TimeDisplay::Remaining,
            T::SetAlwaysOnTop(on) => {
                if self.always_on_top != on {
                    self.always_on_top = on;
                    self.apply_always_on_top();
                }
            }
            T::SetDoubleSize(on) => {
                if self.double_size != on {
                    self.toggle_double_size(event_loop);
                }
            }
            T::SetRepeat(on) => {
                if self.repeat != on {
                    self.activate(Action::Repeat, event_loop);
                }
            }
            T::SetShuffle(on) => {
                if self.shuffle != on {
                    self.activate(Action::Shuffle, event_loop);
                }
            }
            T::Exit => self.activate(Action::Close, event_loop),
        }
        for v in [&self.main, &self.eq, &self.pl, &self.prefs, &self.settings]
            .into_iter()
            .flatten()
        {
            v.request_redraw();
        }
    }

    /// Whether the secondary window `kind` is open.
    fn window_open(&self, kind: WinKind) -> bool {
        match kind {
            WinKind::Eq => self.eq.is_some(),
            WinKind::Playlist => self.pl.is_some(),
            WinKind::Prefs => self.prefs.is_some(),
            WinKind::Settings => self.settings.is_some(),
        }
    }

    /// Open (or close) the visualization-plugin window. The active plugin (e.g.
    /// AVS) renders into it itself; wac only creates the window, feeds audio, and
    /// drives frames. No-op with a log if no vis plugin is loaded.
    fn toggle_vis_window(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(w) = self.vis_window.take() {
            if let Some(p) = self.vis_host.active_mut() {
                p.quit();
            }
            drop(w);
            return;
        }
        if self.vis_host.is_empty() {
            tracing::warn!(
                "no visualization plugins loaded — drop avs.{} into {}/vis/",
                std::env::consts::DLL_EXTENSION,
                config::config_dir().display(),
            );
            return;
        }
        let plugin_name = self
            .vis_host
            .active_name()
            .unwrap_or("visualization")
            .to_string();
        let attrs = Window::default_attributes()
            .with_title(&plugin_name)
            .with_inner_size(LogicalSize::new(512.0, 384.0));
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Arc::new(w),
            Err(e) => {
                tracing::error!("failed to create vis window: {e}");
                return;
            }
        };
        let size = window.inner_size();
        match (window.window_handle(), window.display_handle()) {
            (Ok(wh), Ok(dh)) => {
                let (raw_w, raw_d) = (wh.as_raw(), dh.as_raw());
                let want = self.vis_preset.clone();
                if let Some(p) = self.vis_host.active_mut() {
                    p.init(raw_w, raw_d, size.width.max(1), size.height.max(1));
                    // Restore the last-used preset if still present, else the
                    // first (a preset saved under the other plugin won't match
                    // this one's list, so switching plugins falls back cleanly).
                    let list = p.presets();
                    let pick = want
                        .filter(|n| list.contains(n))
                        .or_else(|| list.first().cloned());
                    if let Some(name) = &pick {
                        p.load_preset(name);
                    }
                    if let Some(name) = p.current_preset() {
                        window.set_title(&vis_title(&plugin_name, &name));
                        self.vis_preset = Some(name);
                    }
                }
            }
            _ => {
                tracing::error!("vis window: no raw window/display handle");
                return;
            }
        }
        window.request_redraw();
        self.vis_window = Some(window);
    }

    /// Render one frame of the active visualization plugin: build the Winamp-
    /// shaped `VisData` from recent stereo PCM and hand it to the plugin.
    fn render_vis(&mut self) {
        if self.vis_window.is_none() {
            return;
        }
        let (left, right, rate) = match &self.engine {
            Some(e) => {
                let (l, r) = e.peek_stereo(1024);
                (l, r, e.output_sample_rate())
            }
            None => (vec![0.0; 1024], vec![0.0; 1024], 44_100),
        };
        let data = self.vis_analyzer.build(&left, &right, rate, 2);
        if let Some(p) = self.vis_host.active_mut() {
            p.render(&data);
        }
    }

    /// Forward a preset/picker input to the active vis plugin, then sync the
    /// window title + persisted preset name and request a redraw.
    fn vis_input(&mut self, ev: vis_api::VisInput) {
        let mut current = None;
        if let Some(p) = self.vis_host.active_mut() {
            p.input(ev);
            current = p.current_preset();
        }
        if let Some(name) = current {
            let plugin = self.vis_host.active_name().unwrap_or("visualization");
            if let Some(w) = &self.vis_window {
                w.set_title(&vis_title(plugin, &name));
            }
            self.vis_preset = Some(name);
        }
        if let Some(w) = &self.vis_window {
            w.request_redraw();
        }
    }

    /// Switch to the next loaded vis plugin (settings-panel row). If the vis
    /// window is open, the outgoing plugin is shut down and the incoming one
    /// re-initialized on a fresh window (close → switch → reopen).
    fn cycle_vis_plugin(&mut self, event_loop: &ActiveEventLoop) {
        if self.vis_host.len() < 2 {
            return;
        }
        self.switch_vis_plugin(event_loop, vis_host::VisHost::cycle_active);
    }

    /// Make the loaded vis plugin named `name` (its full `VisPlugin::name()`)
    /// the active one, re-opening the vis window on it if it was open.
    fn select_vis_plugin(&mut self, name: &str, event_loop: &ActiveEventLoop) {
        if self.vis_host.active_name() == Some(name) {
            return;
        }
        self.switch_vis_plugin(event_loop, |host| host.set_active_by_name(name));
    }

    /// Change the active vis plugin with `switch`. A live vis window is closed
    /// first (shutting the outgoing plugin down) and re-opened on the new one.
    fn switch_vis_plugin(
        &mut self,
        event_loop: &ActiveEventLoop,
        switch: impl FnOnce(&mut vis_host::VisHost),
    ) {
        let was_open = self.vis_window.is_some();
        if was_open {
            self.toggle_vis_window(event_loop);
        }
        switch(&mut self.vis_host);
        if was_open {
            self.toggle_vis_window(event_loop);
        }
    }

    /// Whether a titlebar press on window `id` completes a double-click (and
    /// records the press otherwise). Used for double-click-to-shade.
    fn is_double_title_click(&mut self, id: WindowId) -> bool {
        let now = Instant::now();
        let dbl = matches!(self.last_title_click, Some((wid, t))
            if wid == id && now.duration_since(t) < DOUBLE_CLICK);
        self.last_title_click = if dbl { None } else { Some((id, now)) };
        dbl
    }
    /// Apply (or clear) the main window's region-shape mask from the skin's
    /// `normal` polygon. Skins without a region stay rectangular. No-op while
    /// shaded (the shade bar is rectangular).
    fn apply_main_region_mask(&mut self) {
        let mask = self
            .skin
            .region
            .coverage_mask("normal", CANVAS_W as u32, CANVAS_H as u32);
        if let Some(v) = self.main.as_mut() {
            match &mask {
                Some(m) => v
                    .renderer
                    .set_region_mask(Some((m, CANVAS_W as u32, CANVAS_H as u32))),
                None => v.renderer.set_region_mask(None),
            }
        }
    }

    /// Toggle the main window between full and shade (collapsed) mode.
    /// Toggle the main window between full and shade (collapsed) mode. Falls
    /// back to re-creating the window where the compositor refuses the size (see
    /// [`crate::app_windows::resize_view`]) — without that, shade mode on
    /// Hyprland left the window at its full height with the 14px bar stretched
    /// over it.
    fn toggle_shade(&mut self, event_loop: &ActiveEventLoop) {
        self.shaded = !self.shaded;
        let h = if self.shaded {
            main_window::SHADE_H
        } else {
            CANVAS_H
        };
        let level = self.window_level();
        let scale = self.ui_scale();
        if app_windows::resize_view(
            &mut self.main,
            &self.skin,
            event_loop,
            CANVAS_W,
            h,
            scale,
            level,
        ) {
            self.forget_window_interaction();
        }
        if self.shaded {
            // The shade bar is rectangular — drop the region shape.
            if let Some(v) = self.main.as_mut() {
                v.renderer.set_region_mask(None);
            }
        } else {
            self.apply_main_region_mask();
        }
        self.redraw_main();
    }

    /// Persist the current state to the config file.
    fn save_config(&self) {
        let (volume, eq_enabled, eq_preamp, eq_gains) = match &self.engine {
            Some(e) => (
                e.volume(),
                e.eq_enabled(),
                e.eq_preamp(),
                (0..audio::EQ_BANDS).map(|i| e.eq_band(i)).collect(),
            ),
            None => (1.0, false, 0.0, vec![0.0; audio::EQ_BANDS]),
        };
        let viz_mode = match self.viz_mode {
            main_window::VizMode::Spectrum => 0,
            main_window::VizMode::Scope => 1,
            main_window::VizMode::Off => 2,
        };
        config::Config {
            volume,
            balance: self.balance,
            eq_enabled,
            eq_auto: self.eq_auto,
            // Flatten the default preset to [preamp, band0..9] for TOML.
            eq_default_preset: self.eq_default_preset.map(|(pre, gains)| {
                let mut v = Vec::with_capacity(11);
                v.push(pre);
                v.extend_from_slice(&gains);
                v
            }),
            eq_preamp,
            eq_gains,
            replaygain_mode: self.engine.as_ref().map_or(0, AudioEngine::replaygain_mode),
            replaygain_preamp: self
                .engine
                .as_ref()
                .map_or(0.0, AudioEngine::replaygain_preamp),
            clip_guard: self.engine.as_ref().is_none_or(AudioEngine::clip_guard),
            dither: self.engine.as_ref().is_none_or(AudioEngine::dither),
            crossfade_secs: self
                .engine
                .as_ref()
                .map_or(2.0, AudioEngine::crossfade_secs),
            crossfade_manual_secs: self
                .engine
                .as_ref()
                .map_or(0.0, AudioEngine::crossfade_manual_secs),
            output_buffer_ms: self
                .engine
                .as_ref()
                .map_or(500, AudioEngine::output_buffer_ms),
            output_device: self.output_device.clone(),
            exclusive_output: self.exclusive_output,
            title_format: tracks::title_format(),
            fade_in_secs: self.engine.as_ref().map_or(0.5, AudioEngine::fade_in_secs),
            fade_out_stop_secs: self
                .engine
                .as_ref()
                .map_or(1.0, AudioEngine::fade_out_stop_secs),
            fade_out_pause_secs: self
                .engine
                .as_ref()
                .map_or(0.2, AudioEngine::fade_out_pause_secs),
            viz_mode,
            vis_preset: self.vis_preset.clone(),
            vis_plugin: self.vis_host.active_name().map(str::to_string),
            shuffle: self.shuffle,
            repeat: self.repeat,
            pl_width: self.pl_size.0,
            pl_height: self.pl_size.1,
            double_size: self.double_size,
            always_on_top: self.always_on_top,
            window_snap: self.window_snap,
            enqueue_by_default: self.enqueue_by_default,
            follow_source_rate: self.follow_source_rate,
            single_instance: self.single_instance,
            show_eq: self.eq.is_some(),
            show_pl: self.pl.is_some(),
            show_prefs: self.prefs.is_some(),
            show_settings: self.settings.is_some(),
            // Save outer positions where the platform reports them (Wayland won't,
            // so those stay None and are simply not restored).
            main_pos: self.main.as_ref().and_then(View::position),
            eq_pos: self.eq.as_ref().and_then(View::position),
            pl_pos: self.pl.as_ref().and_then(View::position),
            prefs_pos: self.prefs.as_ref().and_then(View::position),
            settings_pos: self.settings.as_ref().and_then(View::position),
            dsp: self.dsp_state(),
            skin: Some(self.skin_path.display().to_string()),
            tracks: self
                .playlist
                .tracks
                .iter()
                .map(|t| t.path.display().to_string())
                .collect(),
            current: self.playlist.current,
            // Where playback stopped, so the next launch resumes the track.
            position_secs: self.engine.as_ref().map_or(0.0, AudioEngine::position_secs),
        }
        .save();
    }

    /// Persist window visibility/geometry the moment it changes, so a
    /// non-graceful exit (force-kill, crash, logout) keeps the latest layout —
    /// [`save_config`](Self::save_config) only runs on a clean quit. Called every
    /// `about_to_wait` tick.
    ///
    /// Visibility changes (a window opened or closed) flush immediately;
    /// position/size changes (a drag or resize) are throttled to one write per
    /// [`AUTOSAVE_THROTTLE`] so a drag's `Moved` storm doesn't thrash the disk.
    /// When a geometry change is throttled, returns the time its deferred flush
    /// is due, so the caller can wake to write it even if no further events
    /// arrive. Under Wayland positions are always `None`, so only visibility ever
    /// triggers a save there.
    fn autosave_layout(&mut self, now: Instant) -> Option<Instant> {
        let show = [
            self.eq.is_some(),
            self.pl.is_some(),
            self.prefs.is_some(),
            self.settings.is_some(),
        ];
        let pos = [
            self.main.as_ref().and_then(View::position),
            self.eq.as_ref().and_then(View::position),
            self.pl.as_ref().and_then(View::position),
            self.prefs.as_ref().and_then(View::position),
            self.settings.as_ref().and_then(View::position),
        ];
        let vis_changed = show != self.saved_show;
        let geo_changed = pos != self.saved_pos || self.pl_size != self.saved_pl_size;
        if !vis_changed && !geo_changed {
            return None;
        }
        // Throttle geometry-only churn (window drags); visibility flushes at once.
        if !vis_changed && now.duration_since(self.last_autosave) < AUTOSAVE_THROTTLE {
            return Some(self.last_autosave + AUTOSAVE_THROTTLE);
        }
        self.save_config();
        self.saved_show = show;
        self.saved_pos = pos;
        self.saved_pl_size = self.pl_size;
        self.last_autosave = now;
        None
    }

    /// Snapshot the DSP chain (name, enabled, parameter values) in chain order,
    /// for persistence.
    fn dsp_state(&self) -> Vec<config::DspPluginState> {
        let Some(engine) = &self.engine else {
            return Vec::new();
        };
        engine
            .dsp_plugins()
            .into_iter()
            .enumerate()
            .map(|(i, (name, enabled))| config::DspPluginState {
                name,
                enabled,
                params: engine.dsp_params(i).iter().map(|p| p.value).collect(),
            })
            .collect()
    }
    /// Switch the audio output device, recreating the engine (the sample
    /// rate/channel count are baked into the engine's shared state, so a device
    /// change needs a fresh engine). All settings + the current track/position
    /// are carried across; `device = None` means the system default.
    pub(crate) fn set_output_device(&mut self, device: Option<String>) {
        // Record the choice before trying to honour it. The panel's selection
        // stands whether or not the device opens, so the next −/+ steps from
        // where the user actually is rather than from whatever last worked.
        self.output_label =
            crate::app_settings::device_label(device.as_deref(), self.exclusive_output);
        self.output_device = device.clone();
        self.output_retry = None;
        self.rebuild_engine(device, None);
    }

    /// Reopen the output at `rate` — the playing file's own — so it is not
    /// resampled on the way out. Does nothing unless the rate actually differs
    /// from the one the engine is built around, since the rebuild costs a gap.
    pub(crate) fn reopen_at_rate(&mut self, rate: u32) {
        let Some(e) = self.engine.as_ref() else {
            return;
        };
        if e.output_sample_rate() == rate {
            return;
        }
        let device = self.output_device.clone();
        tracing::info!(
            from = e.output_sample_rate(),
            to = rate,
            "reopening the output at the source rate"
        );
        self.rebuild_engine(device, Some(rate));
    }

    /// Rebuild the engine on `device` (and optionally at `want_rate`), carrying
    /// every setting and the current track/position across. The sample rate and
    /// channel count are baked into the engine's shared state, so both a device
    /// change and a rate change need a fresh one.
    fn rebuild_engine(&mut self, device: Option<String>, want_rate: Option<u32>) {
        // Deliberately not conditional on an engine existing. It used to be,
        // and that was the whole failure: one device that would not open left
        // `self.engine` at `None`, and from there every later attempt returned
        // here immediately — the picker was inert and the player silent until
        // it was restarted.
        if let Some(old) = self.engine.as_ref() {
            self.audio = AudioSettings::from_engine(old);
        }
        let was_playing = self.engine.as_ref().is_some_and(AudioEngine::is_playing);
        let position = self.engine.as_ref().map_or(0.0, AudioEngine::position_secs);
        let dsp_init: Vec<DspInit> = self
            .dsp_state()
            .into_iter()
            .map(|d| DspInit {
                name: d.name,
                enabled: d.enabled,
                params: d.params,
            })
            .collect();
        let track = self
            .playlist
            .current
            .and_then(|i| self.playlist.tracks.get(i))
            .map(|t| t.path.clone());

        // Drop the old engine first (releases the device), then open the new one.
        self.engine = None;
        match AudioEngine::new(dsp_init, device.as_deref(), want_rate) {
            Ok(e) => {
                self.audio.apply(&e);
                e.set_balance(self.balance);
                if let Some(path) = track {
                    e.load(&path);
                    if position > 0.0 {
                        e.seek(position);
                    }
                    if was_playing {
                        e.play();
                    }
                }
                tracing::info!(
                    device = ?e.active_output_device(),
                    rate = e.output_sample_rate(),
                    "output engine rebuilt"
                );
                self.engine = Some(e);
                self.output_retry = None;
                self.enqueue_next();
            }
            Err(err) => {
                // Not fatal, and not a reason to pick a different device: the
                // selection is the user's. Arm a backoff instead, so a device
                // that is merely busy starts playing the moment it frees up.
                tracing::warn!(
                    error = %err,
                    device = ?device,
                    "selected output device would not open; retrying"
                );
                let backoff = self
                    .output_retry
                    .map_or(OUTPUT_RETRY_MIN, |(_, b)| (b * 2).min(OUTPUT_RETRY_MAX));
                self.output_retry = Some((Instant::now() + backoff, backoff));
            }
        }
    }

    /// Retry a selected device that would not open. Called from the UI tick;
    /// costs one `Instant` comparison while there is an engine.
    fn poll_output_retry(&mut self) {
        if self.engine.is_some() {
            return;
        }
        let Some((at, _)) = self.output_retry else {
            return;
        };
        if Instant::now() < at {
            return;
        }
        let device = self.output_device.clone();
        self.rebuild_engine(device, None);
        if self.engine.is_some() {
            self.redraw_settings();
            self.redraw_main();
        }
    }

    /// Switch the display-title format and reformat every queued track's title
    /// from its retained raw tags (no disk I/O).
    pub(crate) fn apply_title_format(&mut self, fmt: u8) {
        tracks::set_title_format(fmt);
        let fmt = tracks::title_format();
        for t in &mut self.playlist.tracks {
            t.title = tracks::format_title(
                fmt,
                t.artist.as_deref(),
                t.title_tag.as_deref(),
                t.album.as_deref(),
                &t.path,
            );
        }
        self.redraw_main();
        self.redraw_pl();
    }

    /// Hot-swap to a different skin: reload it and re-upload textures everywhere.
    fn load_skin(&mut self, path: PathBuf) {
        let skin = match Skin::load(&path) {
            Ok(s) => s,
            Err(e) => {
                tracing::error!(path = %path.display(), error = %e, "skin load failed");
                return;
            }
        };
        for v in [
            &mut self.main,
            &mut self.eq,
            &mut self.pl,
            &mut self.prefs,
            &mut self.settings,
        ]
        .into_iter()
        .flatten()
        {
            upload_skin_textures(&mut v.renderer, &skin);
            v.window.request_redraw();
        }
        tracing::info!(path = %path.display(), "skin hot-swapped");
        self.skin = skin;
        self.skin_path = path;
        // Re-shape the main window for the new skin (unless collapsed to shade).
        if !self.shaded {
            self.apply_main_region_mask();
        }
    }

    /// Cycle to the next discovered skin (hot-swap).
    fn cycle_skin(&mut self) {
        if self.skin_paths.is_empty() {
            return;
        }
        let idx = self
            .skin_paths
            .iter()
            .position(|p| *p == self.skin_path)
            .unwrap_or(0);
        let next = self.skin_paths[(idx + 1) % self.skin_paths.len()].clone();
        self.load_skin(next);
    }
    // --- main window ---

    /// Set the stereo balance (`[-1, 1]`, 0 = centered), apply it to the engine
    /// (panning the output), and keep it for persistence.
    fn set_balance(&mut self, b: f32) {
        self.balance = b.clamp(-1.0, 1.0);
        if let Some(e) = &self.engine {
            e.set_balance(self.balance);
        }
    }
}
impl ApplicationHandler<UserEvent> for App {
    /// Tear the visualization plugin down before the windows are destroyed. The
    /// plugin's softbuffer surface borrows the vis window's raw handle, so it
    /// must be dropped (via `quit`) while the window is still alive — otherwise
    /// dropping it during `App` teardown touches a destroyed window (a Windows
    /// `STATUS_ACCESS_VIOLATION` on exit).
    fn exiting(&mut self, _event_loop: &ActiveEventLoop) {
        if self.vis_window.is_some() {
            if let Some(p) = self.vis_host.active_mut() {
                p.quit();
            }
            self.vis_window = None;
        }
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: UserEvent) {
        match event {
            // A second launch (or MPRIS OpenUri) forwarded files — an empty
            // list is a bare focus ping.
            UserEvent::Open(paths) => {
                if !paths.is_empty() {
                    self.add_tracks(collect_tracks(&paths));
                }
                self.focus_main();
            }
            UserEvent::Mpris(action) => self.dispatch_mpris(action, event_loop),
            UserEvent::Tray(action) => self.dispatch_tray(action, event_loop),
        }
    }

    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.main.is_some() {
            return;
        }
        let ui_scale = self.ui_scale();
        self.main = Some(View::new(event_loop, &self.skin, "wac", ui_scale));
        // Restore the secondary windows that were open at last exit. On a true
        // first run the config defaults reproduce Winamp's startup layout:
        // EQ + playlist shown, the DSP plugins and settings panels hidden.
        if self.init_show_eq {
            self.eq = Some(View::new(
                event_loop,
                &self.skin,
                "wac — equalizer",
                ui_scale,
            ));
        }
        if self.init_show_pl {
            self.pl = Some(self.new_pl_view(event_loop));
        }
        if self.init_show_prefs {
            self.prefs = Some(View::sized(
                event_loop,
                &self.skin,
                "wac — dsp plugins",
                prefs_window::W,
                prefs_window::H,
                None,
                ui_scale,
            ));
        }
        if self.init_show_settings {
            self.settings = Some(View::sized(
                event_loop,
                &self.skin,
                "wac — settings",
                settings_window::W,
                settings_window::H,
                None,
                ui_scale,
            ));
        }
        // Restore saved window positions (no-op under Wayland). On a true first
        // run there are none yet, so place main/EQ/playlist in Winamp's stacked
        // default; the hidden DSP/settings panels keep the OS default until shown.
        self.restore_positions();
        // Shape the main window to the skin's region polygon, if any.
        self.apply_main_region_mask();
        // Paint each window's first frame now (while still hidden) so it reveals
        // already skinned rather than flashing blank — and so backends that won't
        // deliver RedrawRequested to a hidden window still get an initial paint.
        self.redraw_main();
        self.redraw_eq();
        self.redraw_pl();
        self.redraw_prefs();
        self.redraw_settings();
        if self.always_on_top {
            self.apply_always_on_top();
        }
        // Pre-queue the track after the restored/initial one for gapless playback.
        self.enqueue_next();
        // With AUTO on, apply the restored track's per-file/default EQ preset.
        if self.eq_auto
            && let Some(path) = self
                .playlist
                .current
                .and_then(|i| self.playlist.tracks.get(i))
                .map(|t| t.path.clone())
        {
            self.auto_apply_eq_preset(&path);
            self.redraw_eq();
        }
        tracing::info!(textures = self.skin.bitmaps.len(), "windows ready");
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, id: WindowId, event: WindowEvent) {
        // The visualization-plugin window is self-contained: the plugin owns its
        // rendering, so we only route frame/resize/close to it.
        if self.vis_window.as_ref().is_some_and(|w| w.id() == id) {
            use vis_api::VisInput;
            use winit::keyboard::{Key, NamedKey};
            match event {
                WindowEvent::RedrawRequested => self.render_vis(),
                WindowEvent::Resized(sz) => {
                    if let Some(p) = self.vis_host.active_mut() {
                        p.resize(sz.width.max(1), sz.height.max(1));
                    }
                }
                WindowEvent::CloseRequested => {
                    if let Some(p) = self.vis_host.active_mut() {
                        p.quit();
                    }
                    self.vis_window = None;
                }
                // Preset switching + picker navigation (Winamp-style hotkeys).
                WindowEvent::KeyboardInput { event, .. }
                    if event.state == ElementState::Pressed =>
                {
                    let picker = self.vis_host.active_mut().is_some_and(|p| p.picker_open());
                    match event.logical_key {
                        Key::Named(NamedKey::Tab) => self.vis_input(VisInput::TogglePicker),
                        Key::Named(NamedKey::ArrowUp) => self.vis_input(VisInput::NavUp),
                        Key::Named(NamedKey::ArrowDown) => self.vis_input(VisInput::NavDown),
                        Key::Named(NamedKey::ArrowLeft) => self.vis_input(VisInput::Prev),
                        Key::Named(NamedKey::ArrowRight) => self.vis_input(VisInput::Next),
                        Key::Named(NamedKey::Enter) => self.vis_input(VisInput::Confirm),
                        // Space = jump to a random preset (the classic AVS
                        // hotkey); inert while the picker is open so it can't
                        // yank the list mid-browse.
                        Key::Named(NamedKey::Space) if !picker => {
                            self.vis_input(VisInput::Random);
                        }
                        Key::Named(NamedKey::Escape) => {
                            if picker {
                                self.vis_input(VisInput::Cancel);
                            } else if self
                                .vis_window
                                .as_ref()
                                .is_some_and(|w| w.fullscreen().is_some())
                            {
                                // Leave fullscreen first; a second Esc closes.
                                if let Some(w) = &self.vis_window {
                                    w.set_fullscreen(None);
                                }
                            } else {
                                if let Some(p) = self.vis_host.active_mut() {
                                    p.quit();
                                }
                                self.vis_window = None;
                            }
                        }
                        Key::Character(ref c) => match c.as_str() {
                            "r" | "R" => self.vis_input(VisInput::Random),
                            "n" | "N" => self.vis_input(VisInput::Next),
                            "p" | "P" => self.vis_input(VisInput::Prev),
                            // Classic AVS also binds y/u to prev/next.
                            "y" | "Y" => self.vis_input(VisInput::Prev),
                            "u" | "U" => self.vis_input(VisInput::Next),
                            _ => {}
                        },
                        _ => {}
                    }
                }
                // Double-click toggles borderless fullscreen (classic Winamp
                // vis behavior).
                WindowEvent::MouseInput {
                    state: ElementState::Pressed,
                    button: MouseButton::Left,
                    ..
                } => {
                    if self.is_double_title_click(id)
                        && let Some(w) = &self.vis_window
                    {
                        let goal = if w.fullscreen().is_some() {
                            None
                        } else {
                            Some(Fullscreen::Borderless(None))
                        };
                        w.set_fullscreen(goal);
                    }
                }
                _ => {}
            }
            return;
        }
        // Files dropped from the OS file manager are added to the playlist,
        // whichever window they land on (one event per file/dir).
        if let WindowEvent::DroppedFile(path) = &event {
            self.append_tracks(collect_tracks(std::slice::from_ref(path)));
            return;
        }
        // Titlebar drag lifecycle (positioning platforms). A titlebar press is
        // *armed*, then promoted to a real OS drag once the cursor moves past a
        // threshold (so a double-click to shade never enters the modal loop).
        // While dragging, the dragged window's docked group is carried with it
        // live (`Moved`); a lone window snaps to its neighbours on the button-up
        // winit synthesizes at drag-end. We never reposition the *dragged*
        // window — the OS modal loop owns it; doing so would fight it (Windows).
        if let WindowEvent::CursorMoved { position, .. } = &event
            && self.promote_pending_drag(id, *position)
        {
            return;
        }
        if let WindowEvent::Moved(pos) = &event {
            if self.drag.as_ref().is_some_and(|d| d.id == id) {
                self.move_group_live(*pos);
            }
            return;
        }
        if let WindowEvent::MouseInput {
            state: ElementState::Released,
            button: MouseButton::Left,
            ..
        } = &event
        {
            self.pending_drag = None;
            self.finish_drag(id);
            // Fall through so the window's own Released handling still runs.
        }
        if self.main.as_ref().is_some_and(|v| v.window.id() == id) {
            self.main_event(event_loop, event);
        } else if self.eq.as_ref().is_some_and(|v| v.window.id() == id) {
            self.eq_event(event_loop, event);
        } else if self.pl.as_ref().is_some_and(|v| v.window.id() == id) {
            self.pl_event(event_loop, event);
        } else if self.prefs.as_ref().is_some_and(|v| v.window.id() == id) {
            self.prefs_event(event);
        } else if self.settings.as_ref().is_some_and(|v| v.window.id() == id) {
            self.settings_event(event_loop, event);
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        // Rebuild the output stream if the device dropped it (a PipeWire restart,
        // a DAC unplugged). One atomic load while the stream is healthy. This
        // runs every TICK during playback, and on the next event when idle —
        // which includes the click or key that starts playback again.
        if let Some(e) = self.engine.as_mut() {
            e.poll_output();
        } else {
            self.poll_output_retry();
        }

        // Global media keys: drain any presses and run them on the transport.
        let hk_actions = self.hotkeys.as_ref().map(hotkeys::Hotkeys::poll);
        for action in hk_actions.into_iter().flatten() {
            self.dispatch_hotkey(action, event_loop);
        }

        // Fold in asynchronously-read tags/durations: tracks are added as
        // filename stubs, then completed here as the meta-loader answers.
        let metas = self.meta.poll();
        if !metas.is_empty() {
            for (path, m) in metas {
                for t in self.playlist.tracks.iter_mut().filter(|t| t.path == path) {
                    t.duration = m.duration;
                    t.artist.clone_from(&m.artist);
                    t.title_tag.clone_from(&m.title);
                    t.album.clone_from(&m.album);
                    t.title = tracks::format_title(
                        tracks::title_format(),
                        t.artist.as_deref(),
                        t.title_tag.as_deref(),
                        t.album.as_deref(),
                        &t.path,
                    );
                }
            }
            if let Some(v) = &self.pl {
                v.request_redraw();
            }
            // The main window's marquee shows the current track's title.
            if let Some(v) = &self.main {
                v.request_redraw();
            }
        }

        // Gapless: the decoder may have flowed into the pre-queued track. Sync the
        // playlist's current index and queue the following track.
        let ac = self.engine.as_ref().map_or(0, AudioEngine::advance_count);
        let mut advanced = false;
        while ac > self.last_advance {
            self.last_advance += 1;
            if let Some(n) = self.enqueued.filter(|&n| n < self.playlist.tracks.len()) {
                self.playlist.current = Some(n);
                self.playlist.select_only(n);
                self.playlist
                    .ensure_visible(n, playlist_window::visible_rows(self.pl_size.1));
            }
            self.enqueue_next();
            advanced = true;
        }
        if advanced {
            self.was_finished = false;
            if let Some(v) = &self.main {
                v.request_redraw();
            }
            if let Some(v) = &self.pl {
                v.request_redraw();
            }
        }

        // Auto-advance fallback: when a track ends with nothing queued (end of
        // playlist), the `was_finished` latch advances once (which pauses).
        let finished = self.engine.as_ref().is_some_and(AudioEngine::is_finished);
        if finished && !self.was_finished {
            self.advance();
        }
        self.was_finished = finished;

        // Publish player state to MPRIS (the handle diffs, so this only costs
        // D-Bus traffic when something observable changed).
        if let Some(m) = &self.mpris {
            m.update(self.mpris_snapshot());
        }
        // Likewise the tray menu and tooltip.
        if self.tray.is_some() {
            let snapshot = self.tray_snapshot();
            if let Some(t) = &mut self.tray {
                t.update(snapshot);
            }
        }

        let now = Instant::now();
        // Earliest time we must wake up again (None = wait for the next event).
        let mut wake: Option<Instant> = None;

        // Auto-repeat a held parameter stepper in the prefs window.
        if let Some((p, dir, due)) = self.prefs_param_held {
            if now >= due {
                self.step_param(p, dir);
                let due = now + REPEAT_INTERVAL;
                self.prefs_param_held = Some((p, dir, due));
                wake = Some(due);
            } else {
                wake = Some(due);
            }
        }

        // While playing, repaint the main window periodically so the position
        // bar advances.
        let playing = self.engine.as_ref().is_some_and(AudioEngine::is_playing);
        if playing {
            // Auto-scroll the title (paused while the user is dragging it).
            if !matches!(self.main_grab, Some(Hit::Title)) {
                self.marquee_px += 0.3; // ~6 px/s at the 50 ms tick
            }
            let tick = now + TICK;
            wake = Some(wake.map_or(tick, |w| w.min(tick)));
            if let Some(v) = &self.main {
                v.request_redraw();
            }
            // Keep the shaded playlist's mini time readout advancing too.
            if self.pl_shaded
                && let Some(v) = &self.pl
            {
                v.request_redraw();
            }
        }

        // Keep repainting while the song-title fade-in runs, so a title change
        // right before a pause/stop still fades all the way in.
        if !playing && self.title_fade.elapsed() < TITLE_FADE {
            if let Some(v) = &self.main {
                v.request_redraw();
            }
            let tick = now + TICK;
            wake = Some(wake.map_or(tick, |w| w.min(tick)));
        }

        // Drive the visualization plugin at a fixed ~30 fps while its window is
        // open. Gate `request_redraw` on the schedule: calling it every iteration
        // posts an immediate repaint that defeats the `WaitUntil`, free-running
        // the softbuffer present to ~1000 fps and pegging a core.
        if let Some(w) = &self.vis_window {
            if now >= self.vis_next_frame {
                w.request_redraw();
                self.vis_next_frame = now + Duration::from_millis(33);
            }
            wake = Some(wake.map_or(self.vis_next_frame, |x| x.min(self.vis_next_frame)));
        }

        // Persist any window open/close/move/resize promptly, so a force-kill
        // keeps the latest layout (the exit-time save only covers clean quits).
        // A throttled geometry change returns a deferred flush time to wake for.
        if let Some(due) = self.autosave_layout(now) {
            wake = Some(wake.map_or(due, |w| w.min(due)));
        }

        // A selected device that would not open: wake for the retry. Without
        // this the loop sleeps until the next click, and "starts playing the
        // moment it frees up" would mean "the next time you touch something".
        if let Some((due, _)) = self.output_retry
            && self.engine.is_none()
        {
            wake = Some(wake.map_or(due, |w| w.min(due)));
        }

        // winit doesn't wake for global-hotkey events, so tick to poll them.
        if self.hotkeys.is_some() {
            let due = now + HOTKEY_POLL;
            wake = Some(wake.map_or(due, |w| w.min(due)));
        }

        // While background tag reads are outstanding, tick to fold them in
        // (the worker thread can't wake the winit loop directly).
        if self.meta.pending() {
            let due = now + Duration::from_millis(100);
            wake = Some(wake.map_or(due, |w| w.min(due)));
        }

        match wake {
            Some(t) => event_loop.set_control_flow(ControlFlow::WaitUntil(t)),
            None => event_loop.set_control_flow(ControlFlow::Wait),
        }
    }
}

fn main() {
    init_tracing();
    tracing::info!(version = env!("CARGO_PKG_VERSION"), "wac starting");

    let args = Args::parse();

    // Debug: decode a file and print stats (no audio device, no window).
    if let Some(path) = &args.probe {
        do_probe(path);
        return;
    }
    // Debug: run the full audio engine for ~1.5s and report the play position.
    if let Some(path) = &args.selftest {
        do_selftest(path);
        return;
    }

    // A true first run = no config file written yet. Only then do we queue the
    // bundled demo track; once the user has run the app (config saved on exit),
    // we never auto-load it again, even if they later clear the playlist.
    let first_run = !config::Config::path().exists();
    let config = config::Config::load();

    // Skin: CLI arg > saved config > default.
    let skin_path = args
        .skin
        .clone()
        .or_else(|| config.skin.as_ref().map(PathBuf::from))
        .unwrap_or_else(|| PathBuf::from(DEFAULT_SKIN));
    let skin = match Skin::load(&skin_path) {
        Ok(s) => {
            tracing::info!(path = %skin_path.display(), sheets = s.bitmaps.len(), "skin loaded");
            s
        }
        Err(e) => {
            tracing::error!(path = %skin_path.display(), error = %e, "failed to load skin");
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
    if let Some(path) = args.shot_eq {
        save_eq_screenshot(&skin, &path);
        return;
    }
    if let Some(path) = args.shot_pl {
        save_pl_screenshot(&skin, &path);
        return;
    }
    if let Some(path) = args.shot_prefs {
        save_prefs_screenshot(&skin, &path);
        return;
    }
    if let Some(path) = args.shot_settings {
        save_settings_screenshot(&skin, &path);
        return;
    }
    if let Some(path) = args.shot_shade {
        let textures: Vec<(&str, &[u8], u32, u32)> = skin
            .bitmaps
            .iter()
            .map(|(k, b)| (*k, b.rgba.as_slice(), b.width, b.height))
            .collect();
        let demo = main_window::Display {
            title: "wac - shade mode",
            title_color: [0.0, 1.0, 0.0, 1.0],
            title_alpha: 1.0,
            marquee_px: 0.0,
            time_secs: 125,
            time_negative: false,
            state: main_window::PlayState::Playing,
            stereo: true,
            working: false,
            bitrate_kbps: 0,
            sample_rate_hz: 0,
            position: 0.4,
            has_track: true,
        };
        let rgba = render::capture_offscreen(
            CANVAS_W as u32,
            main_window::SHADE_H as u32,
            &textures,
            &main_window::shade_sprites(&demo),
        );
        image::save_buffer(
            &path,
            &rgba,
            CANVAS_W as u32,
            main_window::SHADE_H as u32,
            image::ColorType::Rgba8,
        )
        .expect("write png");
        tracing::info!(path = %path.display(), "wrote shade screenshot");
        return;
    }
    if let Some(path) = args.shot_eq_shade {
        let textures: Vec<(&str, &[u8], u32, u32)> = skin
            .bitmaps
            .iter()
            .map(|(k, b)| (*k, b.rgba.as_slice(), b.width, b.height))
            .collect();
        // Sample volume (0.7) + slightly left balance (-0.3) to show both thumbs.
        let rgba = render::capture_offscreen(
            CANVAS_W as u32,
            eq_window::SHADE_H as u32,
            &textures,
            &eq_window::shade_sprites(0.7, -0.3),
        );
        image::save_buffer(
            &path,
            &rgba,
            CANVAS_W as u32,
            eq_window::SHADE_H as u32,
            image::ColorType::Rgba8,
        )
        .expect("write png");
        tracing::info!(path = %path.display(), "wrote EQ shade screenshot");
        return;
    }

    // Single-instance mode: if a primary is already running, forward our --play
    // paths to it and exit; otherwise become the primary and hold the listener
    // to serve once the event loop's proxy exists. Done before opening the audio
    // device so a forwarding launch never grabs it. Any IPC error degrades to a
    // normal standalone launch. (All headless --shot* modes have returned above.)
    let mut ipc_listener = None;
    if config.single_instance {
        match single_instance::acquire(&args.play) {
            Ok(Role::Secondary) => {
                tracing::info!("forwarded files to running instance; exiting");
                return;
            }
            Ok(Role::Primary(l)) => ipc_listener = Some(l),
            Err(e) => tracing::warn!(error = %e, "single-instance disabled this launch"),
        }
    }

    // Open the audio output; continue without sound if it fails. The saved DSP
    // chain (order, enabled flags, parameters) is restored as the host is built.
    let dsp_init = config
        .dsp
        .iter()
        .map(|d| DspInit {
            name: d.name.clone(),
            enabled: d.enabled,
            params: d.params.clone(),
        })
        .collect();
    let engine = match AudioEngine::new(dsp_init, config.output_device.as_deref(), None) {
        Ok(e) => Some(e),
        Err(e) => {
            tracing::error!(error = %e, "audio init failed; continuing without sound");
            None
        }
    };

    // The settings the engine carries, held outside it so that a device which
    // refuses to open later does not take them down with it.
    let audio = AudioSettings {
        volume: config.volume,
        eq_enabled: config.eq_enabled,
        eq_preamp: config.eq_preamp,
        eq_gains: config.eq_gains.to_vec(),
        rg_mode: config.replaygain_mode,
        rg_preamp: config.replaygain_preamp,
        clip_guard: config.clip_guard,
        dither: config.dither,
        crossfade_secs: config.crossfade_secs,
        crossfade_manual_secs: config.crossfade_manual_secs,
        output_buffer_ms: config.output_buffer_ms,
        fade_in_secs: config.fade_in_secs,
        fade_out_stop_secs: config.fade_out_stop_secs,
        fade_out_pause_secs: config.fade_out_pause_secs,
    };
    if let Some(e) = &engine {
        audio.apply(e);
        e.set_balance(config.balance);
    }

    // Apply the saved title format before building any tracks, so their display
    // titles are formatted correctly from the start.
    set_title_format(config.title_format);

    // Playlist: CLI `--play` (auto-plays) takes precedence over the saved playlist.
    // Only the restored playlist resumes its last playback position.
    let (tracks, current, auto_play, position_secs) = if !args.play.is_empty() {
        let t = collect_tracks(&args.play);
        let cur = (!t.is_empty()).then_some(0);
        (t, cur, true, 0.0)
    } else if first_run {
        // First launch ever: queue the bundled demo (not auto-played) so there's
        // something to play right away.
        match find_demo() {
            Some(demo) => {
                tracing::info!(path = %demo.display(), "first run: queued bundled demo track");
                let t = collect_tracks(&[demo]);
                let cur = (!t.is_empty()).then_some(0);
                (t, cur, false, 0.0)
            }
            None => (Vec::new(), None, false, 0.0),
        }
    } else {
        let mut t = collect_tracks(&config.tracks.iter().map(PathBuf::from).collect::<Vec<_>>());
        let mut cur = config.current.filter(|&i| i < t.len());
        let mut pos = config.position_secs;
        // Empty saved playlist: fall back to the bundled demo so there's always
        // something to play (quick testing), same as a first run.
        if t.is_empty()
            && let Some(demo) = find_demo()
        {
            tracing::info!(path = %demo.display(), "empty playlist: queued bundled demo track");
            t = collect_tracks(&[demo]);
            cur = (!t.is_empty()).then_some(0);
            pos = 0.0;
        }
        (t, cur, false, pos)
    };

    let event_loop = EventLoop::<UserEvent>::with_user_event()
        .build()
        .expect("create event loop");
    event_loop.set_control_flow(ControlFlow::Wait);

    // Serve forwarded launches: a background thread accepts connections and
    // wakes the event loop with the received paths via this proxy.
    if let Some(listener) = ipc_listener {
        let proxy = event_loop.create_proxy();
        std::thread::spawn(move || single_instance::serve(listener, proxy));
    }

    // MPRIS media controls (Linux session bus): remote commands wake the event
    // loop through the proxy; best-effort, `None` without D-Bus.
    let mpris = mpris::Mpris::new(event_loop.create_proxy());
    // System-tray icon; created here on the UI thread, whose winit message loop
    // also serves it on Windows. Best-effort, `None` without a tray host.
    let tray = tray::Tray::new(event_loop.create_proxy());

    let mut app = App::new(Startup {
        skin,
        skin_path,
        engine,
        output_device: config.output_device.clone(),
        exclusive_output: config.exclusive_output,
        audio,
        tracks,
        current,
        auto_play,
        viz_mode: viz_mode_from_u8(config.viz_mode),
        vis_preset: config.vis_preset.clone(),
        vis_plugin: config.vis_plugin.clone(),
        shuffle: config.shuffle,
        repeat: config.repeat,
        balance: config.balance,
        eq_auto: config.eq_auto,
        // Unflatten the stored [preamp, band0..9] (length 11) into a tuple.
        eq_default_preset: config
            .eq_default_preset
            .as_ref()
            .and_then(|v| (v.len() >= 11).then(|| (v[0], std::array::from_fn(|i| v[i + 1])))),
        pl_size: (config.pl_width, config.pl_height),
        double_size: config.double_size,
        always_on_top: config.always_on_top,
        window_snap: config.window_snap,
        enqueue_by_default: config.enqueue_by_default,
        follow_source_rate: config.follow_source_rate,
        single_instance: config.single_instance,
        show_eq: config.show_eq,
        show_pl: config.show_pl,
        show_prefs: config.show_prefs,
        show_settings: config.show_settings,
        main_pos: config.main_pos,
        eq_pos: config.eq_pos,
        pl_pos: config.pl_pos,
        prefs_pos: config.prefs_pos,
        settings_pos: config.settings_pos,
        position_secs,
        mpris,
        tray,
    });
    event_loop.run_app(&mut app).expect("run event loop");

    app.save_config();
    single_instance::cleanup();
    tracing::info!("wac exiting");
}

/// Initialize `tracing` with an env-filter. Override verbosity via `RUST_LOG`,
/// e.g. `RUST_LOG=debug`.
fn init_tracing() {
    use tracing_subscriber::{EnvFilter, fmt};

    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    fmt().with_env_filter(filter).init();
}
