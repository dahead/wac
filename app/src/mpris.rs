//! MPRIS (`org.mpris.MediaPlayer2`) — the standard Linux session-bus interface
//! for media players. This is how desktop media keys reach the player on
//! Wayland (the compositor/DE routes them to the focused MPRIS player), and
//! what `playerctl`, waybar widgets, KDE/GNOME media applets etc. talk to.
//! The X11 key-grab path (`hotkeys.rs`) can't work under Wayland; this can.
//!
//! Shape: remote commands (Play, Next, Seek …) arrive on zbus's executor
//! thread and are forwarded to the winit loop as [`UserEvent::Mpris`] via the
//! same [`EventLoopProxy`] the single-instance IPC uses — no polling. State
//! flows the other way through [`Mpris::update`]: the app pushes a [`Snapshot`]
//! from `about_to_wait`, the handle diffs it against the last one, and a small
//! emitter thread turns the diffs into `PropertiesChanged`/`Seeked` signals
//! (D-Bus I/O stays off the UI thread). Property *reads* are served from the
//! shared snapshot directly; `Position` extrapolates from the last sample so
//! it stays live between pushes without ever being signalled (per spec).
//!
//! Everything is best-effort: no session bus (or a taken name) degrades to a
//! warn + `None`, never a startup failure. Non-Linux builds get a stub.

use std::path::PathBuf;

/// A remote transport command received over D-Bus, forwarded to the app as a
/// [`crate::UserEvent::Mpris`]. Mirrors `hotkeys::HotkeyAction` plus the
/// MPRIS-only verbs (seek, volume, shuffle/repeat writes, raise/quit).
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum MprisAction {
    Play,
    Pause,
    PlayPause,
    Stop,
    Next,
    Prev,
    /// Seek relative to the current position (seconds, may be negative).
    SeekBy(f64),
    /// Seek to an absolute position (seconds).
    SetPosition(f64),
    /// Set output volume, `0.0..=1.0`.
    SetVolume(f64),
    SetShuffle(bool),
    SetRepeat(bool),
    Raise,
    Quit,
}

/// Playback status, as MPRIS models it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Playback {
    Playing,
    Paused,
    Stopped,
}

/// The current track, as exposed in the MPRIS `Metadata` property.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TrackMeta {
    /// Playlist index — becomes the `mpris:trackid` object path.
    pub(crate) index: usize,
    pub(crate) title: String,
    pub(crate) artist: Option<String>,
    pub(crate) album: Option<String>,
    pub(crate) length_secs: Option<f64>,
    pub(crate) path: PathBuf,
}

/// One push of player state, built by the app each `about_to_wait` pass. The
/// handle diffs consecutive snapshots, so pushing an unchanged one is free
/// (no D-Bus traffic).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Snapshot {
    pub(crate) status: Playback,
    pub(crate) track: Option<TrackMeta>,
    pub(crate) position_secs: f64,
    pub(crate) volume: f64,
    pub(crate) shuffle: bool,
    pub(crate) repeat: bool,
    /// Whether the playlist has any tracks (drives `CanGoNext`/`CanGoPrevious`).
    pub(crate) has_tracks: bool,
}

#[cfg(target_os = "linux")]
pub(crate) use imp::Mpris;

#[cfg(not(target_os = "linux"))]
pub(crate) use stub::Mpris;

#[cfg(target_os = "linux")]
mod imp {
    use std::collections::HashMap;
    use std::path::{Path, PathBuf};
    use std::sync::mpsc::{Receiver, Sender, channel};
    use std::sync::{Arc, Mutex};
    use std::time::Instant;

    use winit::event_loop::EventLoopProxy;
    use zbus::object_server::SignalEmitter;
    use zbus::zvariant::{ObjectPath, OwnedValue, Value};

    use super::{MprisAction, Playback, Snapshot};
    use crate::UserEvent;

    const PATH: &str = "/org/mpris/MediaPlayer2";
    const NO_TRACK: &str = "/org/mpris/MediaPlayer2/TrackList/NoTrack";

    /// Diff flags accumulated by [`Mpris::update`] and drained by the emitter
    /// thread into `PropertiesChanged`/`Seeked` signals.
    #[derive(Debug, Default)]
    struct Pending {
        status: bool,
        metadata: bool,
        volume: bool,
        shuffle: bool,
        loop_status: bool,
        /// Any of the `Can*` capability flags.
        caps: bool,
        /// A position discontinuity to announce via `Seeked` (seconds).
        seeked: Option<f64>,
    }

    /// State shared between the app-side handle, the D-Bus property getters,
    /// and the emitter thread.
    #[derive(Debug)]
    struct State {
        snap: Snapshot,
        /// When `snap.position_secs` was sampled; `Position` reads extrapolate
        /// from here while playing so they stay live between pushes.
        pos_at: Instant,
        pending: Pending,
    }

    impl State {
        fn initial() -> Self {
            Self {
                snap: Snapshot {
                    status: Playback::Stopped,
                    track: None,
                    position_secs: 0.0,
                    volume: 1.0,
                    shuffle: false,
                    repeat: false,
                    has_tracks: false,
                },
                pos_at: Instant::now(),
                pending: Pending::default(),
            }
        }

        /// Live playback position in seconds (extrapolated while playing).
        fn position(&self) -> f64 {
            let base = self.snap.position_secs;
            if self.snap.status == Playback::Playing {
                base + self.pos_at.elapsed().as_secs_f64()
            } else {
                base
            }
        }
    }

    type SharedProxy = Arc<Mutex<EventLoopProxy<UserEvent>>>;

    /// App-side handle: push state via [`update`](Self::update); dropping it
    /// shuts the emitter thread down and releases the bus name.
    #[derive(Debug)]
    pub(crate) struct Mpris {
        shared: Arc<Mutex<State>>,
        wake: Sender<()>,
    }

    impl Mpris {
        /// Connect to the session bus and claim `org.mpris.MediaPlayer2.wac`
        /// (falling back to a pid-suffixed name if another instance holds it).
        /// `None` (with a warn) if D-Bus is unavailable.
        pub(crate) fn new(proxy: EventLoopProxy<UserEvent>) -> Option<Self> {
            let shared = Arc::new(Mutex::new(State::initial()));
            let proxy: SharedProxy = Arc::new(Mutex::new(proxy));
            let conn = match connect(&proxy, &shared) {
                Ok(c) => c,
                Err(e) => {
                    tracing::warn!(error = %e, "MPRIS unavailable (no session bus?)");
                    return None;
                }
            };
            tracing::info!("MPRIS media controls registered on the session bus");
            let (wake, wake_rx) = channel();
            let thread_shared = Arc::clone(&shared);
            std::thread::Builder::new()
                .name("mpris".into())
                .spawn(move || emitter(&conn, &thread_shared, &wake_rx))
                .ok()?;
            Some(Self { shared, wake })
        }

        /// Push the current player state. Diffs against the previous snapshot
        /// and wakes the emitter thread only when something observable changed.
        pub(crate) fn update(&self, snap: Snapshot) {
            let Ok(mut st) = self.shared.lock() else {
                return;
            };
            let mut pending = std::mem::take(&mut st.pending);
            let old = &st.snap;
            let mut dirty = false;
            if snap.status != old.status {
                pending.status = true;
                dirty = true;
            }
            if (snap.volume - old.volume).abs() > 1e-3 {
                pending.volume = true;
                dirty = true;
            }
            if snap.shuffle != old.shuffle {
                pending.shuffle = true;
                dirty = true;
            }
            if snap.repeat != old.repeat {
                pending.loop_status = true;
                dirty = true;
            }
            let track_changed = snap.track != old.track;
            if track_changed {
                pending.metadata = true;
                dirty = true;
            }
            if snap.has_tracks != old.has_tracks || snap.track.is_some() != old.track.is_some() {
                pending.caps = true;
                dirty = true;
            }
            // A jump the extrapolation can't explain is a seek (or a track
            // switch, whose new position clients must also learn): spec says
            // announce it via `Seeked` — `Position` itself is never signalled.
            let same_track =
                snap.track.as_ref().map(|t| &t.path) == old.track.as_ref().map(|t| &t.path);
            if !same_track || (snap.position_secs - st.position()).abs() > 1.0 {
                pending.seeked = Some(snap.position_secs);
                dirty = true;
            }
            st.snap = snap;
            st.pos_at = Instant::now();
            st.pending = pending;
            if dirty {
                let _ = self.wake.send(());
            }
        }
    }

    /// Build the connection, claiming the well-known name and serving the two
    /// MPRIS interfaces at the canonical object path.
    fn connect(proxy: &SharedProxy, shared: &Arc<Mutex<State>>) -> zbus::Result<zbus::Connection> {
        let build = |name: String| {
            zbus::block_on(async {
                zbus::connection::Builder::session()?
                    .name(name.as_str())?
                    .serve_at(
                        PATH,
                        Root {
                            proxy: Arc::clone(proxy),
                        },
                    )?
                    .serve_at(
                        PATH,
                        Player {
                            proxy: Arc::clone(proxy),
                            shared: Arc::clone(shared),
                        },
                    )?
                    .build()
                    .await
            })
        };
        // The plain name is taken when another wac runs with single-instance
        // off; the spec's escape hatch is a `.instance<pid>` suffix.
        build("org.mpris.MediaPlayer2.wac".into()).or_else(|_| {
            build(format!(
                "org.mpris.MediaPlayer2.wac.instance{}",
                std::process::id()
            ))
        })
    }

    /// Emitter loop: drain diff flags and turn them into D-Bus signals. Exits
    /// when the app-side handle drops (`recv` errors), dropping the connection.
    fn emitter(conn: &zbus::Connection, shared: &Arc<Mutex<State>>, wake: &Receiver<()>) {
        while wake.recv().is_ok() {
            // Coalesce a burst of pushes into one emission pass.
            while wake.try_recv().is_ok() {}
            let pending = match shared.lock() {
                Ok(mut st) => std::mem::take(&mut st.pending),
                Err(_) => return,
            };
            zbus::block_on(async {
                let Ok(ifr) = conn.object_server().interface::<_, Player>(PATH).await else {
                    return;
                };
                let em = ifr.signal_emitter();
                let p = ifr.get().await;
                if pending.status {
                    let _ = p.playback_status_changed(em).await;
                }
                if pending.metadata {
                    let _ = p.metadata_changed(em).await;
                }
                if pending.volume {
                    let _ = p.volume_changed(em).await;
                }
                if pending.shuffle {
                    let _ = p.shuffle_changed(em).await;
                }
                if pending.loop_status {
                    let _ = p.loop_status_changed(em).await;
                }
                if pending.caps {
                    let _ = p.can_go_next_changed(em).await;
                    let _ = p.can_go_previous_changed(em).await;
                    let _ = p.can_play_changed(em).await;
                    let _ = p.can_pause_changed(em).await;
                    let _ = p.can_seek_changed(em).await;
                }
                if let Some(pos) = pending.seeked {
                    let _ = Player::seeked(em, (pos.max(0.0) * 1e6) as i64).await;
                }
            });
        }
    }

    /// `org.mpris.MediaPlayer2` — application-level identity and Raise/Quit.
    struct Root {
        proxy: SharedProxy,
    }

    impl Root {
        fn send(&self, a: MprisAction) {
            if let Ok(p) = self.proxy.lock() {
                let _ = p.send_event(UserEvent::Mpris(a));
            }
        }
    }

    #[zbus::interface(name = "org.mpris.MediaPlayer2")]
    impl Root {
        fn raise(&self) {
            self.send(MprisAction::Raise);
        }

        fn quit(&self) {
            self.send(MprisAction::Quit);
        }

        #[zbus(property)]
        fn can_quit(&self) -> bool {
            true
        }

        #[zbus(property)]
        fn can_raise(&self) -> bool {
            true
        }

        #[zbus(property)]
        fn has_track_list(&self) -> bool {
            false
        }

        #[zbus(property)]
        fn identity(&self) -> &str {
            "wac"
        }

        #[zbus(property)]
        fn supported_uri_schemes(&self) -> Vec<String> {
            vec!["file".into()]
        }

        #[zbus(property)]
        fn supported_mime_types(&self) -> Vec<String> {
            [
                "audio/mpeg",
                "audio/flac",
                "audio/ogg",
                "audio/mp4",
                "audio/aac",
                "audio/wav",
                "audio/aiff",
            ]
            .map(String::from)
            .to_vec()
        }
    }

    /// `org.mpris.MediaPlayer2.Player` — transport, metadata, volume, position.
    struct Player {
        proxy: SharedProxy,
        shared: Arc<Mutex<State>>,
    }

    impl Player {
        fn send(&self, a: MprisAction) {
            if let Ok(p) = self.proxy.lock() {
                let _ = p.send_event(UserEvent::Mpris(a));
            }
        }

        fn snap<T>(&self, f: impl FnOnce(&State) -> T, fallback: T) -> T {
            self.shared.lock().map_or(fallback, |st| f(&st))
        }
    }

    /// The `mpris:trackid` object path for playlist index `i`.
    fn track_path(i: usize) -> String {
        format!("/org/wac/playlist/{i}")
    }

    #[zbus::interface(name = "org.mpris.MediaPlayer2.Player")]
    impl Player {
        fn next(&self) {
            self.send(MprisAction::Next);
        }

        fn previous(&self) {
            self.send(MprisAction::Prev);
        }

        fn pause(&self) {
            self.send(MprisAction::Pause);
        }

        fn play_pause(&self) {
            self.send(MprisAction::PlayPause);
        }

        fn stop(&self) {
            self.send(MprisAction::Stop);
        }

        fn play(&self) {
            self.send(MprisAction::Play);
        }

        /// Relative seek, `offset` in microseconds (may be negative).
        fn seek(&self, offset: i64) {
            self.send(MprisAction::SeekBy(offset as f64 / 1e6));
        }

        /// Absolute seek; per spec, stale `track_id`s (a race with a track
        /// change) are silently ignored.
        fn set_position(&self, track_id: ObjectPath<'_>, position: i64) {
            let current = self.snap(
                |st| st.snap.track.as_ref().map(|t| track_path(t.index)),
                None,
            );
            if current.as_deref() == Some(track_id.as_str()) {
                self.send(MprisAction::SetPosition(position.max(0) as f64 / 1e6));
            }
        }

        /// Open a `file://` URI — routed through the same path as a forwarded
        /// second-instance launch, so it honors the enqueue-vs-play default.
        fn open_uri(&self, uri: &str) {
            if let Some(path) = file_uri_to_path(uri)
                && let Ok(p) = self.proxy.lock()
            {
                let _ = p.send_event(UserEvent::Open(vec![path]));
            }
        }

        #[zbus(signal)]
        async fn seeked(emitter: &SignalEmitter<'_>, position: i64) -> zbus::Result<()>;

        #[zbus(property)]
        fn playback_status(&self) -> String {
            self.snap(
                |st| match st.snap.status {
                    Playback::Playing => "Playing".into(),
                    Playback::Paused => "Paused".into(),
                    Playback::Stopped => "Stopped".into(),
                },
                "Stopped".into(),
            )
        }

        /// wac has no track-repeat mode; the repeat toggle loops the playlist.
        #[zbus(property)]
        fn loop_status(&self) -> String {
            self.snap(
                |st| {
                    if st.snap.repeat {
                        "Playlist".into()
                    } else {
                        "None".into()
                    }
                },
                "None".into(),
            )
        }

        #[zbus(property)]
        fn set_loop_status(&self, status: &str) {
            self.send(MprisAction::SetRepeat(status != "None"));
        }

        #[zbus(property)]
        fn rate(&self) -> f64 {
            1.0
        }

        /// Rate changes are unsupported; accepted and ignored per spec.
        #[zbus(property)]
        fn set_rate(&self, _rate: f64) {}

        #[zbus(property)]
        fn shuffle(&self) -> bool {
            self.snap(|st| st.snap.shuffle, false)
        }

        #[zbus(property)]
        fn set_shuffle(&self, on: bool) {
            self.send(MprisAction::SetShuffle(on));
        }

        #[zbus(property)]
        fn metadata(&self) -> HashMap<String, OwnedValue> {
            let track = self.snap(|st| st.snap.track.clone(), None);
            let mut m = HashMap::new();
            let Some(t) = track else {
                md_insert(&mut m, "mpris:trackid", path_value(NO_TRACK));
                return m;
            };
            md_insert(&mut m, "mpris:trackid", path_value(&track_path(t.index)));
            md_insert(&mut m, "xesam:title", Value::from(t.title.clone()));
            md_insert(&mut m, "xesam:url", Value::from(file_url(&t.path)));
            if let Some(a) = &t.artist {
                md_insert(&mut m, "xesam:artist", Value::from(vec![a.clone()]));
            }
            if let Some(a) = &t.album {
                md_insert(&mut m, "xesam:album", Value::from(a.clone()));
            }
            if let Some(len) = t.length_secs {
                md_insert(&mut m, "mpris:length", Value::from((len * 1e6) as i64));
            }
            m
        }

        #[zbus(property)]
        fn volume(&self) -> f64 {
            self.snap(|st| st.snap.volume, 1.0)
        }

        #[zbus(property)]
        fn set_volume(&self, v: f64) {
            self.send(MprisAction::SetVolume(v.clamp(0.0, 1.0)));
        }

        /// Never signalled (per spec); clients poll or extrapolate from `Seeked`.
        #[zbus(property(emits_changed_signal = "false"))]
        fn position(&self) -> i64 {
            self.snap(|st| (st.position().max(0.0) * 1e6) as i64, 0)
        }

        #[zbus(property)]
        fn minimum_rate(&self) -> f64 {
            1.0
        }

        #[zbus(property)]
        fn maximum_rate(&self) -> f64 {
            1.0
        }

        #[zbus(property)]
        fn can_go_next(&self) -> bool {
            self.snap(|st| st.snap.has_tracks, false)
        }

        #[zbus(property)]
        fn can_go_previous(&self) -> bool {
            self.snap(|st| st.snap.has_tracks, false)
        }

        #[zbus(property)]
        fn can_play(&self) -> bool {
            self.snap(|st| st.snap.has_tracks, false)
        }

        #[zbus(property)]
        fn can_pause(&self) -> bool {
            self.snap(|st| st.snap.has_tracks, false)
        }

        #[zbus(property)]
        fn can_seek(&self) -> bool {
            self.snap(|st| st.snap.track.is_some(), false)
        }

        #[zbus(property(emits_changed_signal = "const"))]
        fn can_control(&self) -> bool {
            true
        }
    }

    /// Insert `v` under `k`, dropping values that can't be owned (never our types).
    fn md_insert(m: &mut HashMap<String, OwnedValue>, k: &str, v: Value<'_>) {
        if let Ok(v) = OwnedValue::try_from(v) {
            m.insert(k.to_string(), v);
        }
    }

    /// A `Value::ObjectPath` for a path we constructed (always valid).
    fn path_value(p: &str) -> Value<'static> {
        ObjectPath::try_from(p.to_string()).map_or_else(|_| Value::from(0i64), Value::from)
    }

    /// Encode an absolute path as a `file://` URL (RFC 3986 percent-encoding;
    /// `/` kept literal).
    fn file_url(path: &Path) -> String {
        use std::fmt::Write as _;
        use std::os::unix::ffi::OsStrExt;
        let mut s = String::from("file://");
        for &b in path.as_os_str().as_bytes() {
            match b {
                b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                    s.push(b as char);
                }
                _ => {
                    let _ = write!(s, "%{b:02X}");
                }
            }
        }
        s
    }

    /// Decode a `file://` URI into a local path (`None` for other schemes or
    /// malformed escapes).
    fn file_uri_to_path(uri: &str) -> Option<PathBuf> {
        use std::os::unix::ffi::OsStringExt;
        let rest = uri.strip_prefix("file://")?;
        // Drop any fragment; file URIs have no query but be permissive.
        let rest = rest.split(['#', '?']).next().unwrap_or(rest);
        let hex = |c: u8| (c as char).to_digit(16).map(|d| d as u8);
        let mut bytes = Vec::with_capacity(rest.len());
        let mut it = rest.bytes();
        while let Some(b) = it.next() {
            if b == b'%' {
                bytes.push((hex(it.next()?)? << 4) | hex(it.next()?)?);
            } else {
                bytes.push(b);
            }
        }
        (!bytes.is_empty()).then(|| PathBuf::from(std::ffi::OsString::from_vec(bytes)))
    }
}

/// Non-Linux stub: MPRIS is a Linux session-bus interface; Windows/macOS use
/// the `global-hotkey` media keys instead.
#[cfg(not(target_os = "linux"))]
mod stub {
    use winit::event_loop::EventLoopProxy;

    use super::Snapshot;
    use crate::UserEvent;

    #[derive(Debug)]
    pub(crate) struct Mpris;

    impl Mpris {
        pub(crate) fn new(_proxy: EventLoopProxy<UserEvent>) -> Option<Self> {
            None
        }

        pub(crate) fn update(&self, _snap: Snapshot) {}
    }
}
