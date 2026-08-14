//! Optional OS-wide media-key shortcuts (play/pause, stop, next, prev) via the
//! `global-hotkey` crate. Works on Windows, macOS and Linux/X11; under Wayland
//! the compositor owns the media keys, so registration is best-effort and they
//! simply won't fire (the app still runs). The event loop polls [`Hotkeys::poll`]
//! and feeds the returned actions to the transport.

use global_hotkey::hotkey::{Code, HotKey};
use global_hotkey::{GlobalHotKeyEvent, GlobalHotKeyManager, HotKeyState};

/// A transport action triggered by a global media key.
#[derive(Clone, Copy, Debug)]
pub(crate) enum HotkeyAction {
    PlayPause,
    Stop,
    Next,
    Prev,
}

pub(crate) struct Hotkeys {
    // Kept alive to hold the OS-level grabs; dropping it unregisters them.
    _manager: GlobalHotKeyManager,
    /// Registered `(hotkey id → action)` pairs.
    bindings: Vec<(u32, HotkeyAction)>,
}

impl Hotkeys {
    /// Register the media keys. `None` if the platform won't grant a manager or
    /// none of the keys could be grabbed (e.g. another app owns them).
    pub(crate) fn new() -> Option<Self> {
        let manager = match GlobalHotKeyManager::new() {
            Ok(m) => m,
            Err(e) => {
                tracing::warn!(error = %e, "global hotkeys unavailable");
                return None;
            }
        };
        let specs = [
            (Code::MediaPlayPause, HotkeyAction::PlayPause),
            (Code::MediaStop, HotkeyAction::Stop),
            (Code::MediaTrackNext, HotkeyAction::Next),
            (Code::MediaTrackPrevious, HotkeyAction::Prev),
        ];
        let mut bindings = Vec::new();
        for (code, action) in specs {
            let hk = HotKey::new(None, code);
            match manager.register(hk) {
                Ok(()) => bindings.push((hk.id(), action)),
                Err(e) => tracing::warn!(?code, error = %e, "register global hotkey failed"),
            }
        }
        if bindings.is_empty() {
            return None;
        }
        tracing::info!(
            count = bindings.len(),
            "global media-key hotkeys registered"
        );
        Some(Self {
            _manager: manager,
            bindings,
        })
    }

    /// Drain pending hotkey presses into transport actions (press edge only).
    pub(crate) fn poll(&self) -> Vec<HotkeyAction> {
        let mut out = Vec::new();
        while let Ok(ev) = GlobalHotKeyEvent::receiver().try_recv() {
            if ev.state != HotKeyState::Pressed {
                continue;
            }
            for &(id, action) in &self.bindings {
                if id == ev.id {
                    out.push(action);
                    break;
                }
            }
        }
        out
    }
}
