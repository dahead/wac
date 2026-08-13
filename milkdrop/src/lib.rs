//! A pure-Rust reimplementation of MilkDrop 1.x (Ryan Geiss's Winamp
//! visualizer), built as a wac visualization plugin over the `vis-api`
//! boundary — the same shape as the `avs` crate.
//!
//! The engine is the classic MilkDrop feedback loop on a CPU framebuffer:
//! each frame the previous frame is warped through a coarse mesh (per-vertex
//! `per_pixel` EEL code driving zoom/rot/warp/stretch), faded by `decay`, then
//! the waveform and borders are drawn on top, and the composite is presented
//! with gamma. Presets are the standard `.milk` INI-style files:
//! scalar defaults plus `per_frame_init_N=` / `per_frame_N=` / `per_pixel_N=`
//! equation lines, interpreted by the shared [`eel`] crate.
//!
//! **Scope:** the warp/composite core (verified against the original
//! milkdropfs.cpp), basic wave modes, inner/outer borders, `q1..q8`, and
//! custom waves/shapes (`wavecode_`/`shapecode_` with their own EEL contexts
//! and `t1..t8`). Not yet ported: video echo, motion vectors, preset
//! blending, and MilkDrop 2's HLSL shaders (`warp_1=`/`comp_1=` blocks are
//! ignored).

pub mod composite;
pub mod custom_shape;
pub mod custom_wave;
pub mod engine;
pub mod motion;
pub mod plugin;
pub mod preset;
pub mod seed;
pub mod vars;
pub mod warp;
pub mod wave;

vis_api::export_vis_plugin!(plugin::MilkPlugin::new());
