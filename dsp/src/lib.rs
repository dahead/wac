//! DSP plugin host (phase: Pipeline).
//!
//! Defines the [`DspPlugin`] trait, built-in reference plugins ([`Gain`],
//! [`Reverb`]), and a [`DspHost`] that runs a chain of plugins and can load
//! external dynamic-library plugins (`.so`/`.dll`/`.dylib`) via `libloading`.
//! Plugins sit in the audio chain
//! **after the EQ** (`decode → resample → EQ → DSP → output`).
//!
//! External plugins are cdylibs that call [`export_plugin!`] to expose a C-ABI
//! entry point. They must be built against this exact `dsp` crate and Rust
//! toolchain — the boundary passes a `Box<dyn DspPlugin>`, whose vtable layout is
//! not a stable ABI.

mod biquad;
mod builtin;
mod dynamics;
mod host;
mod modulation;
mod stereo;
mod tone;

pub use builtin::{Gain, Reverb};
pub use dynamics::{Compressor, Limiter, NoiseGate};
// `Param` is part of the public API (re-exported below alongside the plugins).
pub use host::DspHost;
pub use modulation::{Chorus, Echo, Flanger, Phaser};
pub use stereo::{Mono, StereoWidener, VocalRemover};
pub use tone::{BassBoost, Bitcrusher, Overdrive, TrebleBoost};

/// A tweakable plugin parameter (the UI renders one stepper per parameter).
#[derive(Debug, Clone, Copy)]
pub struct Param {
    /// Short label shown in the UI.
    pub name: &'static str,
    /// Current value.
    pub value: f32,
    pub min: f32,
    pub max: f32,
    /// Step applied by the `−`/`+` buttons.
    pub step: f32,
    /// Optional unit suffix for display (e.g. "dB", "Hz", "ms", "%").
    pub unit: &'static str,
}

impl Param {
    /// Build a parameter descriptor.
    pub fn new(
        name: &'static str,
        value: f32,
        min: f32,
        max: f32,
        step: f32,
        unit: &'static str,
    ) -> Self {
        Self {
            name,
            value,
            min,
            max,
            step,
            unit,
        }
    }
}

/// A processing stage in the audio chain.
///
/// Implementors mutate interleaved `f32` samples in place. `process` runs on the
/// real-time audio thread, so implementations must not allocate, lock, or block
/// on the steady-state path (one-time setup on the first buffer — e.g. sizing a
/// delay line once the channel count is known — is acceptable).
///
/// `samples` is interleaved with `channels` channels: sample `i` belongs to
/// channel `i % channels`. Effects that don't care about channels can ignore it.
pub trait DspPlugin: Send {
    /// Human-readable name shown in the plugin list UI.
    fn name(&self) -> &str;

    /// Process one buffer of interleaved samples in place, at `sample_rate` (Hz)
    /// with `channels` interleaved channels.
    fn process(&mut self, samples: &mut [f32], sample_rate: u32, channels: usize);

    /// The plugin's tweakable parameters (default: none).
    fn params(&self) -> Vec<Param> {
        Vec::new()
    }

    /// Set parameter `index` to `value` (default: no-op). The plugin should clamp
    /// to the parameter's range.
    fn set_param(&mut self, index: usize, value: f32) {
        let _ = (index, value);
    }
}

/// ABI version of the DSP plugin boundary. The host refuses plugins whose
/// compiled-in version differs (or that export no version symbol — older
/// builds): a `DspPlugin` vtable mismatch segfaults, it doesn't error.
/// **Bump on any change** to the [`DspPlugin`] trait or [`Param`].
pub const DSP_ABI_VERSION: u32 = 2;

/// Export a `DspPlugin` from a cdylib as a loadable wac plugin.
///
/// `$ctor` is an expression evaluating to a value implementing [`DspPlugin`].
/// Generates the `wac_dsp_create` C entry point the [`DspHost`] loader expects,
/// plus `wac_dsp_abi_version`, which bakes [`DSP_ABI_VERSION`] into the cdylib
/// so the host can reject an incompatible plugin instead of crashing.
#[macro_export]
macro_rules! export_plugin {
    ($ctor:expr) => {
        /// C-ABI entry point: returns a `*mut Box<dyn DspPlugin>` for the host.
        #[unsafe(no_mangle)]
        pub extern "C" fn wac_dsp_create() -> *mut ::core::ffi::c_void {
            let plugin: ::std::boxed::Box<dyn $crate::DspPlugin> = ::std::boxed::Box::new($ctor);
            ::std::boxed::Box::into_raw(::std::boxed::Box::new(plugin)) as *mut ::core::ffi::c_void
        }

        /// C-ABI handshake: the `dsp` ABI version this plugin was built against.
        #[unsafe(no_mangle)]
        pub extern "C" fn wac_dsp_abi_version() -> u32 {
            $crate::DSP_ABI_VERSION
        }
    };
}
