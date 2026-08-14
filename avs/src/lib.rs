//! A pure-Rust reimplementation of Nullsoft's **Advanced Visualization Studio**
//! (AVS, original 2.81d), packaged as a wac visualization plugin.
//!
//! The host (wac) decodes/outputs audio and feeds this plugin a [`vis_api::VisData`]
//! frame; the plugin owns its window and does all its own rendering — a CPU
//! framebuffer ([`framebuffer`]) run through a tree of [`effect`]s (the
//! [`preset`]), many driven by the [`eel`] expression interpreter, presented via
//! `softbuffer`. This mirrors how the original AVS rendered and blitted itself,
//! independent of Winamp's renderer.

pub mod avi;
pub mod beat;
pub mod blend;
pub mod builder;
pub mod builtin_presets;
mod draw;
// The EEL interpreter lives in its own crate (shared with `milkdrop`);
// re-exported so `crate::eel::…` paths keep working.
pub use eel;
pub mod effect;
pub mod effects;
pub mod engine;
pub use vis_api::font;
pub mod framebuffer;
pub mod plugin;
pub mod preset;
pub mod seed;

pub use engine::AvsEngine;
pub use plugin::AvsPlugin;

// Export the cdylib entry point the host's `VisHost` loader resolves.
vis_api::export_vis_plugin!(crate::AvsPlugin::new());
