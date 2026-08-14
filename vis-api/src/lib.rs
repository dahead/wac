//! The host↔visualization-plugin boundary, modelled on Winamp's `winampVisModule`.
//!
//! wac (the host) does all audio decode/output and, each frame, fills a
//! [`VisData`] (Winamp's `visData` shape: spectrum + waveform, two channels,
//! 576 points each) and calls the active plugin's [`VisPlugin::render`]. The
//! plugin **owns its own window and does all its own rendering** — exactly like
//! the original AVS, which rendered a CPU framebuffer and blitted it itself.
//! The host owns the winit window (a single event loop is mandatory per-OS) and
//! hands the plugin the window's raw handles in [`VisPlugin::init`]; the plugin
//! presents pixels into it (e.g. via `softbuffer`).
//!
//! Like the `dsp` plugin boundary, plugins are cdylibs loaded with `libloading`.
//! The C entry point [`export_vis_plugin!`] generates returns a
//! `*mut Box<dyn VisPlugin>`; the `Box<dyn VisPlugin>` vtable and the
//! `raw-window-handle` enums are **not** a stable ABI, so a plugin must be built
//! against this exact `vis-api` crate, `raw-window-handle` version, and Rust
//! toolchain (same coupling caveat as `dsp`).

use raw_window_handle::{RawDisplayHandle, RawWindowHandle};

pub mod font;
pub mod overlay;

/// ABI version of this plugin boundary. The host refuses to load a plugin
/// whose compiled-in version differs (or that exports no version symbol at
/// all — pre-versioning builds), because a vtable mismatch is a guaranteed
/// segfault, not a graceful error.
///
/// **Bump this whenever the boundary changes shape**: any edit to the
/// [`VisPlugin`] trait (methods added/removed/reordered/resignatured),
/// [`VisData`], [`VisInput`], or a `raw-window-handle` version bump.
///
/// (History: version 1 was the initial Jun-2026 trait; version 2 added preset
/// management + input routing. A stale v1 `libavs.so` crashed the host in
/// `current_preset()` — the bug this constant exists to prevent.)
pub const VIS_ABI_VERSION: u32 = 2;

/// Number of points per channel in each of the spectrum/waveform arrays —
/// Winamp's fixed `visData` width.
pub const VIS_POINTS: usize = 576;

/// A user-input event the host forwards to the active plugin (from keyboard
/// shortcuts on the vis window). The plugin interprets each contextually — e.g.
/// `NavUp`/`NavDown` move the picker selection when the picker is open, while
/// `Next`/`Prev` always cycle the loaded preset. Crossing the plugin boundary,
/// so a plain `#[repr(C)]` enum.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VisInput {
    /// Load the next preset (wrapping).
    Next,
    /// Load the previous preset (wrapping).
    Prev,
    /// Load a random preset.
    Random,
    /// Show/hide the on-screen preset picker.
    TogglePicker,
    /// Move the picker selection up (or no-op if the picker is closed).
    NavUp,
    /// Move the picker selection down (or no-op if the picker is closed).
    NavDown,
    /// Confirm the picker selection (load it and close the picker).
    Confirm,
    /// Dismiss the picker without changing the preset.
    Cancel,
}

/// One frame of audio data handed from the host to the plugin. Mirrors Winamp's
/// `winampVisModule` spectrum/waveform buffers: bytes `0..=255`, with `128` the
/// zero line for the waveform. `#[repr(C)]` so it is a plain POD across the
/// dynamic-library boundary.
#[repr(C)]
#[derive(Clone)]
pub struct VisData {
    /// FFT magnitude per channel (`[left, right]`), `0..=255`.
    pub spectrum: [[u8; VIS_POINTS]; 2],
    /// Raw waveform per channel (`[left, right]`), `0..=255`, `128` = silence.
    pub waveform: [[u8; VIS_POINTS]; 2],
    /// Source sample rate in Hz.
    pub sample_rate: u32,
    /// Number of channels actually carrying data (1 = mono duplicated, 2 = stereo).
    pub channels: u8,
}

impl Default for VisData {
    fn default() -> Self {
        Self {
            spectrum: [[0; VIS_POINTS]; 2],
            waveform: [[128; VIS_POINTS]; 2],
            sample_rate: 44_100,
            channels: 2,
        }
    }
}

impl std::fmt::Debug for VisData {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VisData")
            .field("sample_rate", &self.sample_rate)
            .field("channels", &self.channels)
            .finish_non_exhaustive()
    }
}

/// A visualization plugin. The host drives the lifecycle:
/// `init` once (with the window handles), `resize` on window resize, `render`
/// every frame, and `quit` before the window is destroyed.
///
/// Always called from the host's main/UI thread (the one running the winit
/// event loop and presenting pixels), so this is **not** `Send` — it may hold
/// window-bound, thread-affine state like a `softbuffer` surface.
///
/// # Window-handle validity
/// The [`RawWindowHandle`]/[`RawDisplayHandle`] passed to [`init`](Self::init)
/// are only valid while the host's window lives. The host guarantees the window
/// outlives the plugin and calls [`quit`](Self::quit) (so the plugin can drop
/// any surface holding the handles) **before** destroying the window.
pub trait VisPlugin {
    /// Human-readable name for the plugin list UI.
    fn name(&self) -> &str;

    /// Called once after the host creates the window. `width`/`height` are the
    /// drawable size in physical pixels.
    fn init(&mut self, window: RawWindowHandle, display: RawDisplayHandle, width: u32, height: u32);

    /// The window's drawable size changed (physical pixels).
    fn resize(&mut self, width: u32, height: u32);

    /// Render one frame from `data` and present it to the window.
    fn render(&mut self, data: &VisData);

    /// List loadable presets (e.g. `.avs` files the plugin found). Default: none.
    fn presets(&self) -> Vec<String> {
        Vec::new()
    }

    /// Load the preset named by [`presets`](Self::presets) (or a path). Returns
    /// whether it loaded. Default: no-op.
    fn load_preset(&mut self, _name: &str) -> bool {
        false
    }

    /// Handle a user-input event (preset cycling / picker navigation). The
    /// plugin decides what each event means in its current state. Default: none.
    fn input(&mut self, _ev: VisInput) {}

    /// Whether the on-screen picker overlay is currently open. The host uses
    /// this to route `Esc` (close picker first, else close the window). Default:
    /// always closed.
    fn picker_open(&self) -> bool {
        false
    }

    /// Name of the currently loaded preset, if any (for the window title and
    /// host-side persistence). Default: none.
    fn current_preset(&self) -> Option<String> {
        None
    }

    /// Open the plugin's own config UI (Winamp's "Config" button). Default: none.
    fn config(&mut self) {}

    /// Called before the host destroys the window. Drop any window-bound state.
    fn quit(&mut self) {}
}

/// Export a [`VisPlugin`] from a cdylib as a wac-loadable visualization plugin.
///
/// `$ctor` is an expression evaluating to a value implementing [`VisPlugin`].
/// Generates the `wac_vis_create` C entry point the host's loader expects
/// (mirrors `dsp`'s `export_plugin!`), plus `wac_vis_abi_version`, which bakes
/// [`VIS_ABI_VERSION`] into the cdylib so the host can reject a plugin built
/// against an incompatible boundary instead of segfaulting through a stale
/// vtable.
#[macro_export]
macro_rules! export_vis_plugin {
    ($ctor:expr) => {
        /// C-ABI entry point: returns a `*mut Box<dyn VisPlugin>` for the host.
        #[unsafe(no_mangle)]
        pub extern "C" fn wac_vis_create() -> *mut ::core::ffi::c_void {
            let plugin: ::std::boxed::Box<dyn $crate::VisPlugin> = ::std::boxed::Box::new($ctor);
            ::std::boxed::Box::into_raw(::std::boxed::Box::new(plugin)) as *mut ::core::ffi::c_void
        }

        /// C-ABI handshake: the `vis-api` ABI version this plugin was built against.
        #[unsafe(no_mangle)]
        pub extern "C" fn wac_vis_abi_version() -> u32 {
            $crate::VIS_ABI_VERSION
        }
    };
}
