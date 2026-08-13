//! The plugin chain host: holds plugins (built-in or loaded), runs the enabled
//! ones in order, and loads external dynamic-library plugins (`.so` on Linux,
//! `.dll` on Windows, `.dylib` on macOS).

use std::path::Path;

use libloading::{Library, Symbol};

use crate::DspPlugin;

/// Native dynamic-library extension for plugins on this platform.
#[cfg(windows)]
const PLUGIN_EXT: &str = "dll";
#[cfg(target_os = "macos")]
const PLUGIN_EXT: &str = "dylib";
#[cfg(all(unix, not(target_os = "macos")))]
const PLUGIN_EXT: &str = "so";

/// Symbols that `export_plugin!` defines in a plugin cdylib.
const CREATE_SYMBOL: &[u8] = b"wac_dsp_create";
const ABI_SYMBOL: &[u8] = b"wac_dsp_abi_version";
type CreateFn = unsafe extern "C" fn() -> *mut core::ffi::c_void;
type AbiFn = unsafe extern "C" fn() -> u32;

struct Slot {
    plugin: Box<dyn DspPlugin>,
    enabled: bool,
}

/// An ordered chain of DSP plugins.
#[derive(Default)]
pub struct DspHost {
    slots: Vec<Slot>,
    /// Loaded libraries, kept alive as long as their plugins are in use.
    _libs: Vec<Library>,
}

impl std::fmt::Debug for DspHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("DspHost")
            .field("plugins", &self.slots.len())
            .finish_non_exhaustive()
    }
}

impl DspHost {
    pub fn new() -> Self {
        Self::default()
    }

    /// Append a plugin (initially disabled).
    pub fn add(&mut self, plugin: Box<dyn DspPlugin>) {
        self.slots.push(Slot {
            plugin,
            enabled: false,
        });
    }

    /// Load every native plugin library ([`PLUGIN_EXT`]) in `dir`. Missing dir /
    /// bad plugins are skipped.
    pub fn load_dir(&mut self, dir: &Path) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(PLUGIN_EXT))
            {
                // SAFETY: loading user-supplied native code from the plugin dir;
                // see `load_plugin`'s safety docs (built against this dsp crate).
                match unsafe { load_plugin(&path) } {
                    Ok((lib, plugin)) => {
                        tracing::info!(path = %path.display(), name = plugin.name(), "loaded plugin");
                        self.slots.push(Slot {
                            plugin,
                            enabled: false,
                        });
                        self._libs.push(lib);
                    }
                    Err(e) => {
                        tracing::warn!(path = %path.display(), error = %e, "plugin load failed")
                    }
                }
            }
        }
    }

    /// Run the enabled plugins, in order, over `samples` (`channels` interleaved).
    pub fn process(&mut self, samples: &mut [f32], sample_rate: u32, channels: usize) {
        for slot in &mut self.slots {
            if slot.enabled {
                slot.plugin.process(samples, sample_rate, channels);
            }
        }
    }

    /// `(name, enabled)` for each plugin, in order.
    pub fn list(&self) -> Vec<(String, bool)> {
        self.slots
            .iter()
            .map(|s| (s.plugin.name().to_string(), s.enabled))
            .collect()
    }

    pub fn set_enabled(&mut self, index: usize, enabled: bool) {
        if let Some(s) = self.slots.get_mut(index) {
            s.enabled = enabled;
        }
    }

    /// Parameters of each plugin, in order.
    pub fn all_params(&self) -> Vec<Vec<crate::Param>> {
        self.slots.iter().map(|s| s.plugin.params()).collect()
    }

    /// Parameters of plugin `index` (empty if out of range).
    pub fn params(&self, index: usize) -> Vec<crate::Param> {
        self.slots
            .get(index)
            .map(|s| s.plugin.params())
            .unwrap_or_default()
    }

    /// Set parameter `param` of plugin `plugin` to `value`.
    pub fn set_param(&mut self, plugin: usize, param: usize, value: f32) {
        if let Some(s) = self.slots.get_mut(plugin) {
            s.plugin.set_param(param, value);
        }
    }

    /// Swap two plugins' positions (reordering the chain).
    pub fn swap(&mut self, a: usize, b: usize) {
        if a < self.slots.len() && b < self.slots.len() {
            self.slots.swap(a, b);
        }
    }

    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn is_empty(&self) -> bool {
        self.slots.is_empty()
    }
}

/// Load one plugin from a `.so`.
///
/// # Safety
/// `dlopen`s `path` and calls its `wac_dsp_create`. The returned pointer must be
/// a `*mut Box<dyn DspPlugin>` produced by [`crate::export_plugin!`] in a library
/// built against this exact `dsp` crate and toolchain. Loading arbitrary native
/// code is inherently unsafe; the user controls the plugin directory.
unsafe fn load_plugin(path: &Path) -> Result<(Library, Box<dyn DspPlugin>), String> {
    // SAFETY: caller's contract; the file is a user-provided native library.
    let lib = unsafe { Library::new(path) }.map_err(|e| e.to_string())?;
    // ABI handshake first: a plugin built against a different `DspPlugin`
    // shape segfaults through its vtable instead of failing cleanly. A missing
    // version symbol means a pre-handshake build — equally unloadable.
    // SAFETY: symbol resolved by name; type matches `export_plugin!`'s handshake.
    let abi: Symbol<AbiFn> = unsafe { lib.get(ABI_SYMBOL) }.map_err(|_| {
        format!(
            "no ABI version symbol — built against an old dsp crate; rebuild it \
             (host speaks v{})",
            crate::DSP_ABI_VERSION
        )
    })?;
    // SAFETY: symbol resolved by name; signature per `export_plugin!`.
    let version = unsafe { abi() };
    if version != crate::DSP_ABI_VERSION {
        return Err(format!(
            "ABI version mismatch: plugin v{version}, host v{} — rebuild the plugin",
            crate::DSP_ABI_VERSION
        ));
    }
    // SAFETY: symbol resolved by name; type matches `export_plugin!`'s signature.
    let create: Symbol<CreateFn> = unsafe { lib.get(CREATE_SYMBOL) }.map_err(|e| e.to_string())?;
    // SAFETY: `create` returns a `*mut Box<dyn DspPlugin>` per the macro contract.
    let plugin = unsafe {
        let raw = create() as *mut Box<dyn DspPlugin>;
        *Box::from_raw(raw)
    };
    Ok((lib, plugin))
}
