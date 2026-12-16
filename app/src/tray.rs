//! The system-tray icon (Linux and Windows) with Winamp's main menu: open
//! files, toggle the windows, visualization, options (skins, time display,
//! always on top, double size, repeat, shuffle), playback and exit.
//!
//! The menu is a pure function of player state: the app pushes a
//! [`TraySnapshot`] every `about_to_wait` (like MPRIS), the handle diffs it
//! against the last one, and only a real change rebuilds the native menu and
//! the tooltip. A menu choice never touches the app directly: it is forwarded
//! to the winit loop as [`crate::UserEvent::Tray`] through the event-loop proxy.
//!
//! - **Linux**: a StatusNotifierItem on the session D-Bus (`ksni`), which is
//!   what waybar, KDE, the GNOME AppIndicator extension etc. show. No GTK. The
//!   item is served from ksni's own background thread; state updates go
//!   through a small worker thread so D-Bus I/O stays off the UI thread.
//! - **Windows**: a notification-area icon (`tray-icon`). It lives on the UI
//!   thread, whose winit message loop also pumps the icon's hidden window.
//! - **macOS**: no tray yet; [`Tray::new`] returns `None`.
//!
//! Everything is best-effort: no tray host (or no session bus) degrades to a
//! warn + `None`, never a startup failure.

use std::path::{Path, PathBuf};

use crate::mpris::Playback;

/// A transport command, the same as the main window's buttons.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Transport {
    Previous,
    Play,
    Pause,
    Stop,
    Next,
}

/// Which way a "skip a few seconds" entry seeks.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SeekDirection {
    Back,
    Forward,
}

impl SeekDirection {
    /// How far one entry seeks, like Winamp's "Back/Fwd 5 seconds".
    const STEP_SECS: f64 = 5.0;

    /// The signed seek distance in seconds.
    pub(crate) fn seconds(self) -> f64 {
        match self {
            SeekDirection::Back => -Self::STEP_SECS,
            SeekDirection::Forward => Self::STEP_SECS,
        }
    }
}

/// A window the tray menu shows or hides. The main window is not one of
/// them: closing it quits wac.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrayWindow {
    Playlist,
    Equalizer,
    Dsp,
    Settings,
    Visualization,
}

/// What the main window's time display counts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TimeDisplay {
    Elapsed,
    Remaining,
}

/// The always-on-top state, or that the platform gives apps no say in it
/// (Wayland), in which case the menu leaves the entry out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AlwaysOnTop {
    Unavailable,
    Off,
    On,
}

/// A command chosen in the tray icon's menu, forwarded to the app as a
/// [`crate::UserEvent::Tray`]. Toggles carry the state the user asked for, not
/// "flip it", so a click on a menu built from a slightly older snapshot still
/// does what its checkmark promised.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TrayAction {
    /// Pick files and play them (Winamp's "Play File…", the eject button).
    PlayFiles,
    /// Pick a folder and play the audio files in it.
    PlayFolder,
    Transport(Transport),
    Seek(SeekDirection),
    /// Show (`true`) or hide (`false`) a window.
    ShowWindow(TrayWindow, bool),
    /// Make the loaded vis plugin with this `VisPlugin::name()` the active one.
    SelectVisPlugin(String),
    /// Open the vis window with its preset picker showing.
    VisPresets,
    /// Switch to the skin at this path.
    LoadSkin(PathBuf),
    SetTimeDisplay(TimeDisplay),
    SetAlwaysOnTop(bool),
    SetDoubleSize(bool),
    SetRepeat(bool),
    SetShuffle(bool),
    /// Quit wac, exactly like closing the main window.
    Exit,
}

/// The track the tooltip names.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NowPlaying {
    /// 1-based position in the playlist, as Winamp shows it.
    pub(crate) number: usize,
    /// The playlist's display title (artist – title, or the file name).
    pub(crate) title: String,
}

/// Which of the toggleable windows are open.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) struct OpenWindows {
    pub(crate) playlist: bool,
    pub(crate) equalizer: bool,
    pub(crate) dsp: bool,
    pub(crate) settings: bool,
    pub(crate) visualization: bool,
}

impl OpenWindows {
    fn is_open(self, window: TrayWindow) -> bool {
        match window {
            TrayWindow::Playlist => self.playlist,
            TrayWindow::Equalizer => self.equalizer,
            TrayWindow::Dsp => self.dsp,
            TrayWindow::Settings => self.settings,
            TrayWindow::Visualization => self.visualization,
        }
    }
}

/// Everything the tray menu and tooltip show, built by the app each
/// `about_to_wait` pass. The handle diffs consecutive snapshots, so pushing
/// an unchanged one costs only the build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TraySnapshot {
    pub(crate) playback: Playback,
    pub(crate) now_playing: Option<NowPlaying>,
    /// Whether the playlist has any tracks (Previous/Next need one).
    pub(crate) has_tracks: bool,
    pub(crate) open: OpenWindows,
    /// Full names of the loaded vis plugins, in load order.
    pub(crate) vis_plugins: Vec<String>,
    /// Index into `vis_plugins` of the active one.
    pub(crate) active_vis: Option<usize>,
    /// The skins found next to the current one, sorted.
    pub(crate) skins: Vec<PathBuf>,
    /// Index into `skins` of the loaded one.
    pub(crate) active_skin: Option<usize>,
    pub(crate) time: TimeDisplay,
    pub(crate) always_on_top: AlwaysOnTop,
    pub(crate) double_size: bool,
    pub(crate) repeat: bool,
    pub(crate) shuffle: bool,
}

impl Default for TraySnapshot {
    /// An idle player with no windows, plugins or skins: what the menu shows
    /// before the app's first push.
    fn default() -> Self {
        Self {
            playback: Playback::Stopped,
            now_playing: None,
            has_tracks: false,
            open: OpenWindows::default(),
            vis_plugins: Vec::new(),
            active_vis: None,
            skins: Vec::new(),
            active_skin: None,
            time: TimeDisplay::Elapsed,
            always_on_top: AlwaysOnTop::Unavailable,
            double_size: false,
            repeat: false,
            shuffle: false,
        }
    }
}

/// One entry of the tray menu, independent of the platform's menu toolkit.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MenuNode {
    /// A plain command.
    Item {
        label: String,
        action: TrayAction,
        enabled: bool,
    },
    /// A command shown with a checkmark; `action` is what a click does.
    Check {
        label: String,
        action: TrayAction,
        checked: bool,
        enabled: bool,
    },
    /// Mutually exclusive choices; `selected` indexes `options`.
    Radio {
        options: Vec<RadioOption>,
        selected: Option<usize>,
    },
    Submenu {
        label: String,
        children: Vec<MenuNode>,
        enabled: bool,
    },
    Separator,
}

/// One choice of a [`MenuNode::Radio`] group.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RadioOption {
    pub(crate) label: String,
    pub(crate) action: TrayAction,
}

fn item(label: &str, action: TrayAction, enabled: bool) -> MenuNode {
    MenuNode::Item {
        label: label.into(),
        action,
        enabled,
    }
}

/// A checkmark entry whose click asks for the opposite of `checked`.
fn check(label: &str, checked: bool, enabled: bool, set: impl Fn(bool) -> TrayAction) -> MenuNode {
    MenuNode::Check {
        label: label.into(),
        action: set(!checked),
        checked,
        enabled,
    }
}

fn submenu(label: &str, children: Vec<MenuNode>) -> MenuNode {
    let enabled = !children.is_empty();
    MenuNode::Submenu {
        label: label.into(),
        children,
        enabled,
    }
}

/// The skin's menu label: its file name without `.wsz`.
fn skin_label(path: &Path) -> String {
    path.file_stem().map_or_else(
        || path.display().to_string(),
        |s| s.to_string_lossy().into_owned(),
    )
}

impl TraySnapshot {
    /// The tray menu for this state, in Winamp's main-menu order.
    pub(crate) fn menu(&self) -> Vec<MenuNode> {
        let window = |label: &str, w: TrayWindow| {
            check(label, self.open.is_open(w), true, |on| {
                TrayAction::ShowWindow(w, on)
            })
        };
        vec![
            item("Play File…", TrayAction::PlayFiles, true),
            item("Play Folder…", TrayAction::PlayFolder, true),
            MenuNode::Separator,
            window("Playlist Editor", TrayWindow::Playlist),
            window("Equalizer", TrayWindow::Equalizer),
            window("DSP Plugins", TrayWindow::Dsp),
            window("Settings", TrayWindow::Settings),
            submenu("Visualization", self.visualization_menu()),
            MenuNode::Separator,
            submenu("Options", self.options_menu()),
            submenu("Playback", self.playback_menu()),
            MenuNode::Separator,
            item("Exit", TrayAction::Exit, true),
        ]
    }

    fn visualization_menu(&self) -> Vec<MenuNode> {
        let any = !self.vis_plugins.is_empty();
        let mut menu = vec![check(
            "Show Visualization",
            self.open.visualization,
            any,
            |on| TrayAction::ShowWindow(TrayWindow::Visualization, on),
        )];
        menu.push(item("Presets…", TrayAction::VisPresets, any));
        if any {
            menu.push(MenuNode::Separator);
            menu.push(MenuNode::Radio {
                options: self
                    .vis_plugins
                    .iter()
                    .map(|name| RadioOption {
                        label: crate::vis_host::short_name(name).into(),
                        action: TrayAction::SelectVisPlugin(name.clone()),
                    })
                    .collect(),
                selected: self.active_vis,
            });
        }
        menu
    }

    fn options_menu(&self) -> Vec<MenuNode> {
        let skins = self
            .skins
            .iter()
            .map(|path| RadioOption {
                label: skin_label(path),
                action: TrayAction::LoadSkin(path.clone()),
            })
            .collect();
        let time = |label: &str, t: TimeDisplay| RadioOption {
            label: label.into(),
            action: TrayAction::SetTimeDisplay(t),
        };
        let mut menu = vec![
            submenu(
                "Skins",
                if self.skins.is_empty() {
                    Vec::new()
                } else {
                    vec![MenuNode::Radio {
                        options: skins,
                        selected: self.active_skin,
                    }]
                },
            ),
            MenuNode::Separator,
            MenuNode::Radio {
                options: vec![
                    time("Time Elapsed", TimeDisplay::Elapsed),
                    time("Time Remaining", TimeDisplay::Remaining),
                ],
                selected: Some(match self.time {
                    TimeDisplay::Elapsed => 0,
                    TimeDisplay::Remaining => 1,
                }),
            },
            MenuNode::Separator,
        ];
        match self.always_on_top {
            AlwaysOnTop::Unavailable => {}
            AlwaysOnTop::Off | AlwaysOnTop::On => menu.push(check(
                "Always On Top",
                self.always_on_top == AlwaysOnTop::On,
                true,
                TrayAction::SetAlwaysOnTop,
            )),
        }
        menu.extend([
            check(
                "Double Size",
                self.double_size,
                true,
                TrayAction::SetDoubleSize,
            ),
            MenuNode::Separator,
            check("Repeat", self.repeat, true, TrayAction::SetRepeat),
            check("Shuffle", self.shuffle, true, TrayAction::SetShuffle),
        ]);
        menu
    }

    fn playback_menu(&self) -> Vec<MenuNode> {
        let t = |label: &str, cmd: Transport, enabled: bool| {
            item(label, TrayAction::Transport(cmd), enabled)
        };
        let seekable = self.playback != Playback::Stopped;
        vec![
            t("Previous", Transport::Previous, self.has_tracks),
            t("Play", Transport::Play, self.has_tracks),
            t(
                "Pause",
                Transport::Pause,
                self.playback == Playback::Playing,
            ),
            t("Stop", Transport::Stop, self.playback != Playback::Stopped),
            t("Next", Transport::Next, self.has_tracks),
            MenuNode::Separator,
            item(
                "Back 5 Seconds",
                TrayAction::Seek(SeekDirection::Back),
                seekable,
            ),
            item(
                "Forward 5 Seconds",
                TrayAction::Seek(SeekDirection::Forward),
                seekable,
            ),
        ]
    }

    /// The hover text, Winamp style: "3. Artist - Title - wac [Paused]", or
    /// just "wac" with no current track.
    pub(crate) fn tooltip(&self) -> String {
        let Some(np) = &self.now_playing else {
            return APP_NAME.into();
        };
        let state = match self.playback {
            Playback::Playing => "",
            Playback::Paused => " [Paused]",
            Playback::Stopped => " [Stopped]",
        };
        format!("{}. {} - {APP_NAME}{state}", np.number, np.title)
    }
}

/// The app's name as the tray shows it (item title, idle tooltip).
const APP_NAME: &str = "wac";

/// The tray icon's picture, drawn in code so every platform shows the same
/// thing without shipping an image file: a rounded dark square with an orange
/// "play" triangle.
#[derive(Debug, Clone, PartialEq, Eq)]
struct IconImage {
    /// Width and height in pixels (the icon is square).
    size: u32,
    /// Row-major, straight-alpha RGBA, `size * size * 4` bytes.
    rgba: Vec<u8>,
}

impl IconImage {
    /// Edge length of the drawn icon; hosts scale it to their tray size.
    const SIZE: u32 = 32;
    const BACKGROUND: [u8; 3] = [0x1e, 0x1e, 0x2a];
    const PLAY: [u8; 3] = [0xf0, 0x8c, 0x1e];

    /// Draw the icon at [`Self::SIZE`].
    fn draw() -> Self {
        let size = Self::SIZE;
        let s = size as f32;
        let radius = s * 0.2;
        // The triangle: left edge at 34 % of the width, tip at 74 %, spanning
        // 26 %..74 % of the height.
        let (left, tip, top, bottom) = (s * 0.34, s * 0.74, s * 0.26, s * 0.74);
        let mid = (top + bottom) / 2.0;
        let mut rgba = Vec::with_capacity((size * size * 4) as usize);
        for y in 0..size {
            for x in 0..size {
                let (px, py) = (x as f32 + 0.5, y as f32 + 0.5);
                // Distance outside the rounded square's corner arc, if any.
                let cx = px.clamp(radius, s - radius);
                let cy = py.clamp(radius, s - radius);
                let outside = ((px - cx).powi(2) + (py - cy).powi(2)).sqrt() > radius;
                let in_play = px >= left
                    && px <= tip
                    && (py - mid).abs() <= (mid - top) * (tip - px) / (tip - left);
                let pixel = match (outside, in_play) {
                    (true, _) => [0, 0, 0, 0],
                    (false, true) => [Self::PLAY[0], Self::PLAY[1], Self::PLAY[2], 0xff],
                    (false, false) => [
                        Self::BACKGROUND[0],
                        Self::BACKGROUND[1],
                        Self::BACKGROUND[2],
                        0xff,
                    ],
                };
                rgba.extend_from_slice(&pixel);
            }
        }
        Self { size, rgba }
    }

    /// The same pixels as ARGB32 in network byte order, the StatusNotifierItem
    /// `IconPixmap` format.
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    fn argb(&self) -> Vec<u8> {
        self.rgba
            .chunks_exact(4)
            .flat_map(|p| [p[3], p[0], p[1], p[2]])
            .collect()
    }
}

pub(crate) use platform::Tray;

#[cfg(target_os = "linux")]
mod platform {
    use ksni::blocking::TrayMethods;
    use std::sync::Mutex;
    use std::sync::mpsc::{Receiver, Sender, channel};
    use winit::event_loop::EventLoopProxy;

    use super::{APP_NAME, IconImage, MenuNode, TrayAction, TraySnapshot};
    use crate::UserEvent;

    /// The StatusNotifierItem as ksni serves it on its own thread.
    #[derive(Debug)]
    struct Item {
        /// Behind a mutex because ksni wants the item `Send` and the proxy's
        /// `Sync`-ness differs between winit backends.
        proxy: Mutex<EventLoopProxy<UserEvent>>,
        icon: IconImage,
        /// The state the menu and tooltip are built from.
        snapshot: TraySnapshot,
    }

    impl Item {
        fn send(&self, action: TrayAction) {
            if let Ok(p) = self.proxy.lock() {
                // Fails only once the event loop is gone, when nobody listens.
                let _ = p.send_event(UserEvent::Tray(action));
            }
        }
    }

    /// A click handler that forwards `action` to the app.
    fn on_click(action: TrayAction) -> Box<dyn Fn(&mut Item) + Send> {
        Box::new(move |item: &mut Item| item.send(action.clone()))
    }

    /// Translate the platform-neutral menu into ksni's items.
    fn to_ksni(nodes: Vec<MenuNode>) -> Vec<ksni::MenuItem<Item>> {
        use ksni::menu::{CheckmarkItem, RadioGroup, RadioItem, StandardItem, SubMenu};
        nodes
            .into_iter()
            .map(|node| match node {
                MenuNode::Item {
                    label,
                    action,
                    enabled,
                } => StandardItem {
                    label,
                    enabled,
                    activate: on_click(action),
                    ..Default::default()
                }
                .into(),
                MenuNode::Check {
                    label,
                    action,
                    checked,
                    enabled,
                } => CheckmarkItem {
                    label,
                    enabled,
                    checked,
                    activate: on_click(action),
                    ..Default::default()
                }
                .into(),
                MenuNode::Radio { options, selected } => {
                    let (labels, actions): (Vec<RadioItem>, Vec<TrayAction>) = options
                        .into_iter()
                        .map(|o| {
                            let label = RadioItem {
                                label: o.label,
                                ..Default::default()
                            };
                            (label, o.action)
                        })
                        .unzip();
                    RadioGroup {
                        // ksni marks the option at `selected`; an index past the
                        // end marks none.
                        selected: selected.unwrap_or(labels.len()),
                        options: labels,
                        select: Box::new(move |item: &mut Item, i: usize| {
                            if let Some(a) = actions.get(i) {
                                item.send(a.clone());
                            }
                        }),
                    }
                    .into()
                }
                MenuNode::Submenu {
                    label,
                    children,
                    enabled,
                } => SubMenu {
                    label,
                    enabled,
                    submenu: to_ksni(children),
                    ..Default::default()
                }
                .into(),
                MenuNode::Separator => ksni::MenuItem::Separator,
            })
            .collect()
    }

    impl ksni::Tray for Item {
        // A left click opens the menu too: there's nothing else to activate yet.
        const MENU_ON_ACTIVATE: bool = true;

        fn id(&self) -> String {
            APP_NAME.into()
        }

        fn title(&self) -> String {
            APP_NAME.into()
        }

        fn icon_pixmap(&self) -> Vec<ksni::Icon> {
            vec![ksni::Icon {
                width: self.icon.size as i32,
                height: self.icon.size as i32,
                data: self.icon.argb(),
            }]
        }

        fn tool_tip(&self) -> ksni::ToolTip {
            ksni::ToolTip {
                title: self.snapshot.tooltip(),
                ..Default::default()
            }
        }

        fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
            to_ksni(self.snapshot.menu())
        }
    }

    /// App-side handle. The item stays registered until the process exits;
    /// dropping this ends the update worker.
    pub(crate) struct Tray {
        /// Snapshots for the worker, which hands them to ksni.
        updates: Sender<TraySnapshot>,
        /// The last snapshot sent, to skip unchanged pushes.
        last: TraySnapshot,
    }

    impl std::fmt::Debug for Tray {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("Tray").finish_non_exhaustive()
        }
    }

    impl Tray {
        /// Register the tray item on the session bus. `None` (with a warn) if
        /// there is no bus or no tray host (StatusNotifierWatcher) running.
        pub(crate) fn new(proxy: EventLoopProxy<UserEvent>) -> Option<Self> {
            let last = TraySnapshot::default();
            let item = Item {
                proxy: Mutex::new(proxy),
                icon: IconImage::draw(),
                snapshot: last.clone(),
            };
            let handle = match item.spawn() {
                Ok(handle) => handle,
                Err(e) => {
                    tracing::warn!(error = %e, "tray icon unavailable (no tray host?)");
                    return None;
                }
            };
            let (updates, rx) = channel();
            let spawned = std::thread::Builder::new()
                .name("tray-update".into())
                .spawn(move || update_worker(&handle, &rx));
            if let Err(e) = spawned {
                tracing::warn!(error = %e, "tray icon: no update thread, the menu stays static");
            }
            tracing::info!("tray icon registered");
            Some(Self { updates, last })
        }

        /// Show `snapshot` in the menu and tooltip, if it differs from the last
        /// one. Never blocks: the D-Bus side runs on the worker thread.
        pub(crate) fn update(&mut self, snapshot: TraySnapshot) {
            if snapshot != self.last {
                self.last = snapshot.clone();
                // Fails only if the worker is gone; the menu then stays as is.
                let _ = self.updates.send(snapshot);
            }
        }
    }

    /// Hand snapshots to ksni, which rebuilds the menu and emits the D-Bus
    /// change signals. A burst of pushes collapses into its newest. Ends when
    /// the app drops its [`Tray`] or the tray service stops.
    fn update_worker(handle: &ksni::blocking::Handle<Item>, rx: &Receiver<TraySnapshot>) {
        while let Ok(mut snapshot) = rx.recv() {
            while let Ok(newer) = rx.try_recv() {
                snapshot = newer;
            }
            if handle.update(|item| item.snapshot = snapshot).is_none() {
                break;
            }
        }
    }
}

#[cfg(windows)]
mod platform {
    use std::sync::{Arc, Mutex};
    use tray_icon::menu::{
        CheckMenuItem, IsMenuItem, Menu, MenuEvent, MenuId, MenuItem, PredefinedMenuItem, Submenu,
    };
    use tray_icon::{Icon, TrayIcon, TrayIconBuilder};
    use winit::event_loop::EventLoopProxy;

    use super::{IconImage, MenuNode, TrayAction, TraySnapshot};
    use crate::UserEvent;

    /// Which action each native menu entry stands for; replaced on every
    /// menu rebuild and read by the menu-event handler.
    type ActionIds = Arc<Mutex<Vec<(MenuId, TrayAction)>>>;

    /// The notification area cuts tooltips at 127 characters (`szTip`).
    const TOOLTIP_MAX_CHARS: usize = 127;

    /// App-side handle; the icon stays in the notification area as long as this
    /// lives. Must be created and dropped on the UI thread.
    pub(crate) struct Tray {
        icon: TrayIcon,
        ids: ActionIds,
        /// What the native menu and tooltip currently show.
        menu: Vec<MenuNode>,
        tooltip: String,
    }

    impl std::fmt::Debug for Tray {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            f.debug_struct("Tray").finish_non_exhaustive()
        }
    }

    /// Build native entries for `nodes`, recording each clickable one's id.
    fn to_native(
        nodes: &[MenuNode],
        ids: &mut Vec<(MenuId, TrayAction)>,
    ) -> tray_icon::menu::Result<Vec<Box<dyn IsMenuItem>>> {
        let mut out: Vec<Box<dyn IsMenuItem>> = Vec::new();
        for node in nodes {
            match node {
                MenuNode::Item {
                    label,
                    action,
                    enabled,
                } => {
                    let it = MenuItem::new(label, *enabled, None);
                    ids.push((it.id().clone(), action.clone()));
                    out.push(Box::new(it));
                }
                MenuNode::Check {
                    label,
                    action,
                    checked,
                    enabled,
                } => {
                    let it = CheckMenuItem::new(label, *enabled, *checked, None);
                    ids.push((it.id().clone(), action.clone()));
                    out.push(Box::new(it));
                }
                // Windows menus here have no radio items: a checkmark on the
                // selected option looks the same to the user.
                MenuNode::Radio { options, selected } => {
                    for (i, o) in options.iter().enumerate() {
                        let it = CheckMenuItem::new(&o.label, true, *selected == Some(i), None);
                        ids.push((it.id().clone(), o.action.clone()));
                        out.push(Box::new(it));
                    }
                }
                MenuNode::Submenu {
                    label,
                    children,
                    enabled,
                } => {
                    let sub = Submenu::new(label, *enabled);
                    let items = to_native(children, ids)?;
                    let refs: Vec<&dyn IsMenuItem> = items.iter().map(AsRef::as_ref).collect();
                    sub.append_items(&refs)?;
                    out.push(Box::new(sub));
                }
                MenuNode::Separator => out.push(Box::new(PredefinedMenuItem::separator())),
            }
        }
        Ok(out)
    }

    /// The native menu for `nodes`, with the id → action table to match.
    fn build_menu(
        nodes: &[MenuNode],
    ) -> tray_icon::menu::Result<(Menu, Vec<(MenuId, TrayAction)>)> {
        let mut ids = Vec::new();
        let items = to_native(nodes, &mut ids)?;
        let refs: Vec<&dyn IsMenuItem> = items.iter().map(AsRef::as_ref).collect();
        let menu = Menu::new();
        menu.append_items(&refs)?;
        Ok((menu, ids))
    }

    /// `text` cut to what the notification area shows.
    fn clip_tooltip(text: &str) -> String {
        text.chars().take(TOOLTIP_MAX_CHARS).collect()
    }

    impl Tray {
        /// Add the icon to the notification area. Call on the UI thread, whose
        /// winit message loop then pumps the icon's hidden window. `None` (with
        /// a warn) if Windows refuses the icon.
        pub(crate) fn new(proxy: EventLoopProxy<UserEvent>) -> Option<Self> {
            match Self::build(proxy) {
                Ok(tray) => {
                    tracing::info!("tray icon registered");
                    Some(tray)
                }
                Err(e) => {
                    tracing::warn!(error = %e, "tray icon unavailable");
                    None
                }
            }
        }

        fn build(proxy: EventLoopProxy<UserEvent>) -> Result<Self, Box<dyn std::error::Error>> {
            let snapshot = TraySnapshot::default();
            let menu = snapshot.menu();
            let tooltip = snapshot.tooltip();
            let (native, table) = build_menu(&menu)?;
            let ids: ActionIds = Arc::new(Mutex::new(table));
            // Menu clicks arrive on the UI thread from inside the message loop;
            // forward them as user events so the app handles them in order.
            let proxy = Mutex::new(proxy);
            let handler_ids = Arc::clone(&ids);
            MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
                let action = handler_ids.lock().ok().and_then(|ids| {
                    ids.iter()
                        .find(|(id, _)| *id == event.id)
                        .map(|(_, a)| a.clone())
                });
                if let (Some(action), Ok(p)) = (action, proxy.lock()) {
                    // Fails only once the event loop is gone, when nobody listens.
                    let _ = p.send_event(UserEvent::Tray(action));
                }
            }));
            let image = IconImage::draw();
            let icon = TrayIconBuilder::new()
                .with_tooltip(clip_tooltip(&tooltip))
                .with_icon(Icon::from_rgba(image.rgba, image.size, image.size)?)
                .with_menu(Box::new(native))
                .build()?;
            Ok(Self {
                icon,
                ids,
                menu,
                tooltip,
            })
        }

        /// Show `snapshot` in the menu and tooltip: the menu is rebuilt only
        /// when its entries changed, the tooltip only when its text did.
        pub(crate) fn update(&mut self, snapshot: TraySnapshot) {
            let menu = snapshot.menu();
            if menu != self.menu {
                match build_menu(&menu) {
                    Ok((native, table)) => {
                        if let Ok(mut ids) = self.ids.lock() {
                            *ids = table;
                        }
                        self.icon.set_menu(Some(Box::new(native)));
                        self.menu = menu;
                    }
                    Err(e) => tracing::warn!(error = %e, "tray menu rebuild failed"),
                }
            }
            let tooltip = snapshot.tooltip();
            if tooltip != self.tooltip {
                if let Err(e) = self.icon.set_tooltip(Some(clip_tooltip(&tooltip))) {
                    tracing::warn!(error = %e, "tray tooltip update failed");
                }
                self.tooltip = tooltip;
            }
        }
    }
}

#[cfg(not(any(target_os = "linux", windows)))]
mod platform {
    use winit::event_loop::EventLoopProxy;

    use super::TraySnapshot;
    use crate::UserEvent;

    /// No tray on this platform yet.
    #[derive(Debug)]
    pub(crate) struct Tray;

    impl Tray {
        pub(crate) fn new(_proxy: EventLoopProxy<UserEvent>) -> Option<Self> {
            None
        }

        pub(crate) fn update(&mut self, _snapshot: TraySnapshot) {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn playing() -> TraySnapshot {
        TraySnapshot {
            playback: Playback::Playing,
            now_playing: Some(NowPlaying {
                number: 3,
                title: "Artist - Title".into(),
            }),
            has_tracks: true,
            vis_plugins: vec![
                "AVS (Advanced Visualization Studio)".into(),
                "MilkDrop".into(),
            ],
            active_vis: Some(1),
            skins: vec!["skins/cyber.wsz".into(), "skins/wac.wsz".into()],
            active_skin: Some(0),
            always_on_top: AlwaysOnTop::Off,
            ..TraySnapshot::default()
        }
    }

    /// Every node of `nodes`, depth first.
    fn flatten(nodes: &[MenuNode]) -> Vec<&MenuNode> {
        let mut out = Vec::new();
        for n in nodes {
            out.push(n);
            if let MenuNode::Submenu { children, .. } = n {
                out.extend(flatten(children));
            }
        }
        out
    }

    /// The node labelled `label` anywhere in `menu`.
    fn find<'a>(menu: &'a [MenuNode], label: &str) -> Option<&'a MenuNode> {
        flatten(menu).into_iter().find(|n| match n {
            MenuNode::Item { label: l, .. }
            | MenuNode::Check { label: l, .. }
            | MenuNode::Submenu { label: l, .. } => l == label,
            MenuNode::Radio { .. } | MenuNode::Separator => false,
        })
    }

    /// The radio group offering an option labelled `label`.
    fn radio_with<'a>(menu: &'a [MenuNode], label: &str) -> (&'a [RadioOption], Option<usize>) {
        flatten(menu)
            .into_iter()
            .find_map(|n| match n {
                MenuNode::Radio { options, selected }
                    if options.iter().any(|o| o.label == label) =>
                {
                    Some((options.as_slice(), *selected))
                }
                _ => None,
            })
            .expect("radio group")
    }

    #[test]
    fn the_menu_opens_with_play_file_and_ends_with_exit() {
        let menu = playing().menu();
        assert!(matches!(
            &menu[0],
            MenuNode::Item {
                action: TrayAction::PlayFiles,
                ..
            }
        ));
        assert!(matches!(
            menu.last(),
            Some(MenuNode::Item {
                action: TrayAction::Exit,
                ..
            })
        ));
    }

    #[test]
    fn a_checkmark_shows_the_state_and_asks_for_its_opposite() {
        let mut s = playing();
        s.shuffle = true;
        s.open.equalizer = false;
        let menu = s.menu();
        assert_eq!(
            find(&menu, "Shuffle"),
            Some(&MenuNode::Check {
                label: "Shuffle".into(),
                action: TrayAction::SetShuffle(false),
                checked: true,
                enabled: true,
            })
        );
        assert!(matches!(
            find(&menu, "Equalizer"),
            Some(MenuNode::Check {
                action: TrayAction::ShowWindow(TrayWindow::Equalizer, true),
                checked: false,
                ..
            })
        ));
    }

    #[test]
    fn always_on_top_is_left_out_where_the_platform_forbids_it() {
        let mut s = playing();
        assert!(find(&s.menu(), "Always On Top").is_some());
        s.always_on_top = AlwaysOnTop::Unavailable;
        assert!(find(&s.menu(), "Always On Top").is_none());
    }

    #[test]
    fn skins_are_a_radio_group_marking_the_loaded_one() {
        let menu = playing().menu();
        let (options, selected) = radio_with(&menu, "cyber");
        assert_eq!(options.len(), 2);
        assert_eq!(
            options[1].action,
            TrayAction::LoadSkin("skins/wac.wsz".into())
        );
        assert_eq!(selected, Some(0));
    }

    #[test]
    fn vis_plugins_use_their_short_names_and_select_by_full_name() {
        let menu = playing().menu();
        let (options, selected) = radio_with(&menu, "AVS");
        assert_eq!(
            options[0].action,
            TrayAction::SelectVisPlugin("AVS (Advanced Visualization Studio)".into())
        );
        assert_eq!(selected, Some(1));
    }

    #[test]
    fn without_vis_plugins_showing_the_visualization_is_disabled() {
        let s = TraySnapshot::default();
        assert!(matches!(
            find(&s.menu(), "Show Visualization"),
            Some(MenuNode::Check { enabled: false, .. })
        ));
    }

    #[test]
    fn an_empty_playlist_disables_transport_and_a_stopped_player_seeking() {
        let s = TraySnapshot::default();
        let menu = s.menu();
        for label in [
            "Previous",
            "Play",
            "Next",
            "Pause",
            "Stop",
            "Back 5 Seconds",
        ] {
            assert!(
                matches!(
                    find(&menu, label),
                    Some(MenuNode::Item { enabled: false, .. })
                ),
                "{label} should be disabled"
            );
        }
        // Without skins the submenu is there but greyed out.
        assert!(matches!(
            find(&menu, "Skins"),
            Some(MenuNode::Submenu { enabled: false, .. })
        ));
    }

    #[test]
    fn the_time_display_is_a_radio_group() {
        let mut s = playing();
        s.time = TimeDisplay::Remaining;
        let menu = s.menu();
        let (options, selected) = radio_with(&menu, "Time Elapsed");
        assert_eq!(selected, Some(1));
        assert_eq!(
            options[0].action,
            TrayAction::SetTimeDisplay(TimeDisplay::Elapsed)
        );
    }

    #[test]
    fn the_tooltip_names_the_track_and_a_non_playing_state() {
        let mut s = playing();
        assert_eq!(s.tooltip(), "3. Artist - Title - wac");
        s.playback = Playback::Paused;
        assert_eq!(s.tooltip(), "3. Artist - Title - wac [Paused]");
        assert_eq!(TraySnapshot::default().tooltip(), "wac");
    }

    #[test]
    fn seeking_steps_five_seconds_either_way() {
        assert_eq!(SeekDirection::Back.seconds(), -5.0);
        assert_eq!(SeekDirection::Forward.seconds(), 5.0);
    }

    #[test]
    fn the_icon_is_square_rgba_with_transparent_corners_and_an_opaque_center() {
        let img = IconImage::draw();
        let n = img.size as usize;
        assert_eq!(img.rgba.len(), n * n * 4);
        let alpha = |x: usize, y: usize| img.rgba[(y * n + x) * 4 + 3];
        assert_eq!(alpha(0, 0), 0);
        assert_eq!(alpha(n - 1, n - 1), 0);
        assert_eq!(alpha(n / 2, n / 2), 0xff);
        // The center is inside the play triangle, so it's orange.
        let c = (n / 2 * n + n / 2) * 4;
        assert_eq!(&img.rgba[c..c + 3], &IconImage::PLAY);
    }

    #[test]
    fn argb_moves_alpha_first() {
        let img = IconImage {
            size: 1,
            rgba: vec![1, 2, 3, 4],
        };
        assert_eq!(img.argb(), vec![4, 1, 2, 3]);
    }
}
