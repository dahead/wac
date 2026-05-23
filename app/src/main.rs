//! wac — a Wayland-native, Winamp-skinned MP3 player.
//!
//! Entry point and glue: owns the event loop, the windows, and the wiring between
//! skin button hits and audio commands. See `ROADMAP.md` for the phase plan.

fn main() {
    init_tracing();
    tracing::info!(
        version = env!("CARGO_PKG_VERSION"),
        "wac starting (Bootstrap: no UI yet)"
    );

    // Phase Canvas wires up winit + wgpu here. For now, start clean and exit.

    tracing::info!("wac exiting");
}

/// Initialize `tracing` with an env-filter. Override verbosity via `RUST_LOG`,
/// e.g. `RUST_LOG=debug`.
fn init_tracing() {
    use tracing_subscriber::{EnvFilter, fmt};

    let filter = EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new("info"));
    fmt().with_env_filter(filter).init();
}
