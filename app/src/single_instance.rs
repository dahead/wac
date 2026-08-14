//! Single-instance mode: forward a second launch's files to the already-running
//! player instead of opening a new window (Winamp's "allow only one instance").
//!
//! Mechanism: a cross-platform local socket (Unix domain socket on Linux/macOS,
//! a named pipe on Windows) under the per-user config dir. The first instance to
//! launch binds the socket (the *primary*) and listens on a background thread;
//! later launches connect (as a *secondary*), send their `--play` paths, and
//! exit. The listener thread wakes the winit event loop via an [`EventLoopProxy`]
//! carrying a [`UserEvent`], which the app handles by enqueuing the paths.
//!
//! Everything is best-effort: any IPC error degrades gracefully to a normal,
//! standalone launch (logged, never fatal).

use std::io::{Read, Write};
use std::path::PathBuf;

use interprocess::local_socket::prelude::*;
use interprocess::local_socket::{ListenerOptions, Stream};
use winit::event_loop::EventLoopProxy;

use crate::config::config_dir;

/// Custom winit event: paths forwarded from a secondary instance (empty = a
/// bare "focus me" ping).
#[derive(Debug, Clone)]
pub(crate) enum UserEvent {
    Open(Vec<PathBuf>),
}

/// Outcome of [`acquire`]: either we are the primary (and hold the listener to
/// serve), or we forwarded to a running primary and should exit.
pub(crate) enum Role {
    Primary(interprocess::local_socket::Listener),
    Secondary,
}

/// Filesystem path of the Unix socket (also used for stale-file cleanup). Unused
/// on Windows, which uses a namespaced pipe with no filesystem entry.
#[cfg(unix)]
fn socket_path() -> PathBuf {
    config_dir().join("wac.sock")
}

/// Build the local-socket name. Unix: a filesystem path under the (per-user)
/// config dir. Windows: a namespaced pipe name scoped by username so separate
/// users don't collide on the shared pipe namespace.
fn socket_name() -> std::io::Result<interprocess::local_socket::Name<'static>> {
    #[cfg(unix)]
    {
        use interprocess::local_socket::GenericFilePath;
        socket_path().to_fs_name::<GenericFilePath>()
    }
    #[cfg(windows)]
    {
        use interprocess::local_socket::GenericNamespaced;
        let user = std::env::var("USERNAME").unwrap_or_else(|_| "default".into());
        format!("wac-{user}.sock").to_ns_name::<GenericNamespaced>()
    }
}

/// Try to forward `play` to a running primary; if none is reachable, become the
/// primary by binding the socket. Canonicalizes paths before sending (the
/// primary has a different working directory).
pub(crate) fn acquire(play: &[PathBuf]) -> std::io::Result<Role> {
    // A reachable primary accepts the connection: send the paths and exit.
    if let Ok(mut stream) = Stream::connect(socket_name()?) {
        let payload = play
            .iter()
            .filter_map(|p| std::fs::canonicalize(p).ok())
            .map(|p| p.to_string_lossy().into_owned())
            .collect::<Vec<_>>()
            .join("\n");
        // Best-effort: even if the write fails, a live primary exists, so we
        // still hand off rather than opening a duplicate window.
        let _ = stream.write_all(payload.as_bytes());
        let _ = stream.flush();
        return Ok(Role::Secondary);
    }

    // No primary (or a stale socket from a crash): clean up and bind. Binding
    // here — before the slow skin/engine init — closes the startup race.
    let _ = std::fs::create_dir_all(config_dir());
    #[cfg(unix)]
    let _ = std::fs::remove_file(socket_path());
    let listener = ListenerOptions::new().name(socket_name()?).create_sync()?;
    Ok(Role::Primary(listener))
}

/// Run the primary's accept loop (on a background thread). Each connection sends
/// a newline-separated list of absolute paths; we forward them to the event loop
/// via `proxy`. Exits when the event loop is gone (`send_event` errors).
pub(crate) fn serve(
    listener: interprocess::local_socket::Listener,
    proxy: EventLoopProxy<UserEvent>,
) {
    for conn in listener.incoming() {
        let Ok(mut stream) = conn else { continue };
        let mut buf = String::new();
        if stream.read_to_string(&mut buf).is_err() {
            continue;
        }
        let paths: Vec<PathBuf> = buf
            .lines()
            .filter(|l| !l.is_empty())
            .map(PathBuf::from)
            .collect();
        if proxy.send_event(UserEvent::Open(paths)).is_err() {
            break; // event loop closed — nothing left to serve
        }
    }
}

/// Remove the Unix socket file on clean exit (no-op on Windows). A crash leaves
/// it behind, but [`acquire`] cleans up a stale socket on the next launch.
pub(crate) fn cleanup() {
    #[cfg(unix)]
    let _ = std::fs::remove_file(socket_path());
}
