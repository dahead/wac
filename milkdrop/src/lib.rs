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
//! milkdropfs.cpp), all 8 basic wave modes, inner/outer borders, `q1..q32`,
//! custom waves/shapes (`wavecode_`/`shapecode_` with their own EEL contexts
//! and `t1..t8`), video echo + the composite post filters, motion vectors,
//! preset auto-switching with soft-cut blending (timed switches, manual
//! cuts, optional on-beat hard cuts), and **MilkDrop 2 preset shaders**:
//! on the wgpu backend ([`gpu`]), `warp_N=`/`comp_N=` HLSL blocks translate
//! to WGSL ([`hlsl`]) and run with the original's uniform set, noise
//! textures, and blur pyramid ([`gpu::md2`]). The CPU/softbuffer backend
//! remains the fallback (and the test path) and renders MD2 presets through
//! the MD1 fixed pipeline.

pub mod blend;
pub mod border;
pub mod composite;
pub mod custom_shape;
pub mod custom_wave;
pub mod draw;
pub mod engine;
pub mod fft;
pub mod gpu;
pub mod hlsl;
pub mod md2;
pub mod motion;
pub mod plugin;
pub mod preset;
pub mod runtime;
pub mod seed;
pub mod sound;
pub mod vars;
pub mod warp;
pub mod wave;

vis_api::export_vis_plugin!(plugin::MilkPlugin::new());
