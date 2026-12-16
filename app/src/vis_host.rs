//! Host for visualization plugins — the wac analog of Winamp's `vis_*.dll`
//! loader, mirroring [`dsp::DspHost`]. Loads cdylibs from the user's vis-plugin
//! directory via `libloading`, resolving the `wac_vis_create` entry point
//! defined by [`vis_api::export_vis_plugin!`]. The AVS plugin (`avs.so`/`.dll`/
//! `.dylib`) is one of these.
//!
//! Plugins are **not** `Send` (they own window-bound rendering state); the host
//! lives on the UI thread, same as the event loop, so that's fine.

use std::path::Path;

use libloading::{Library, Symbol};
use vis_api::VisPlugin;

/// Native dynamic-library extension for plugins on this platform.
#[cfg(windows)]
const PLUGIN_EXT: &str = "dll";
#[cfg(target_os = "macos")]
const PLUGIN_EXT: &str = "dylib";
#[cfg(all(unix, not(target_os = "macos")))]
const PLUGIN_EXT: &str = "so";

/// Symbols that `export_vis_plugin!` defines in a plugin cdylib.
const CREATE_SYMBOL: &[u8] = b"wac_vis_create";
const ABI_SYMBOL: &[u8] = b"wac_vis_abi_version";
type CreateFn = unsafe extern "C" fn() -> *mut core::ffi::c_void;
type AbiFn = unsafe extern "C" fn() -> u32;

/// The loaded visualization plugins, with one currently active.
#[derive(Default)]
pub struct VisHost {
    plugins: Vec<Box<dyn VisPlugin>>,
    /// Libraries kept alive as long as their plugins are in use.
    _libs: Vec<Library>,
    active: Option<usize>,
}

impl std::fmt::Debug for VisHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("VisHost")
            .field("plugins", &self.plugins.len())
            .field("active", &self.active)
            .finish()
    }
}

impl VisHost {
    pub fn new() -> Self {
        Self::default()
    }

    /// Load every native plugin library in `dir`. Missing dir / bad plugins are
    /// skipped. The first plugin loaded becomes active — paths are sorted so
    /// that pick is deterministic (`read_dir` order is not).
    pub fn load_dir(&mut self, dir: &Path) {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut paths: Vec<_> = entries.flatten().map(|e| e.path()).collect();
        paths.sort();
        for path in paths {
            if path
                .extension()
                .is_some_and(|e| e.eq_ignore_ascii_case(PLUGIN_EXT))
            {
                // SAFETY: loading user-supplied native code from the plugin dir;
                // the library must be built against this exact `vis-api` crate,
                // `raw-window-handle` version, and toolchain (documented caveat).
                match unsafe { load_plugin(&path) } {
                    Ok((lib, plugin)) => {
                        tracing::info!("loaded vis plugin: {} ({})", plugin.name(), path.display());
                        self._libs.push(lib);
                        self.plugins.push(plugin);
                    }
                    Err(e) => tracing::warn!("skip vis plugin {}: {e}", path.display()),
                }
            }
        }
        if self.active.is_none() && !self.plugins.is_empty() {
            self.active = Some(0);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.plugins.is_empty()
    }

    /// Number of loaded plugins.
    pub fn len(&self) -> usize {
        self.plugins.len()
    }

    /// Full names of the loaded plugins, in load order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.plugins.iter().map(|p| p.name())
    }

    /// Name of the active plugin, if any.
    pub fn active_name(&self) -> Option<&str> {
        self.active.map(|i| self.plugins[i].name())
    }

    /// Advance the active plugin to the next loaded one (wrapping). The caller
    /// must `quit()` the outgoing plugin first if its window is live.
    pub fn cycle_active(&mut self) {
        if let Some(i) = self.active
            && !self.plugins.is_empty()
        {
            self.active = Some((i + 1) % self.plugins.len());
        }
    }

    /// Activate the plugin whose `name()` matches (as persisted by
    /// [`active_name`](Self::active_name)). Unknown names keep the current pick.
    pub fn set_active_by_name(&mut self, name: &str) {
        if let Some(i) = self.plugins.iter().position(|p| p.name() == name) {
            self.active = Some(i);
        }
    }

    /// The active plugin, if any.
    pub fn active_mut(&mut self) -> Option<&mut (dyn VisPlugin + 'static)> {
        self.active.map(|i| self.plugins[i].as_mut())
    }
}

/// Short display name for a plugin: the part before any ` (`, so
/// "AVS (Advanced Visualization Studio)" → "AVS", "MilkDrop" → "MilkDrop".
pub fn short_name(name: &str) -> &str {
    name.split(" (").next().unwrap_or(name)
}

/// # Safety
/// `path` must be a cdylib built with `export_vis_plugin!` against this exact
/// `vis-api` crate / `raw-window-handle` version / Rust toolchain. The ABI
/// handshake below catches version drift, but cannot catch a different
/// toolchain at the same version.
unsafe fn load_plugin(path: &Path) -> Result<(Library, Box<dyn VisPlugin>), String> {
    // SAFETY: caller's contract; the file is a user-provided native library.
    let lib = unsafe { Library::new(path) }.map_err(|e| e.to_string())?;
    // ABI handshake first: constructing a trait object from a plugin built
    // against a different `VisPlugin` shape is a guaranteed segfault (a stale
    // plugin once crashed the host inside `current_preset()`). A missing
    // version symbol means a pre-handshake build — equally unloadable.
    // SAFETY: symbol resolved by name; type matches `export_vis_plugin!`'s handshake.
    let abi: Symbol<AbiFn> = unsafe { lib.get(ABI_SYMBOL) }.map_err(|_| {
        format!(
            "no ABI version symbol — built against an old vis-api; rebuild it \
             (host speaks v{})",
            vis_api::VIS_ABI_VERSION
        )
    })?;
    // SAFETY: symbol resolved by name; signature per `export_vis_plugin!`.
    let version = unsafe { abi() };
    if version != vis_api::VIS_ABI_VERSION {
        return Err(format!(
            "ABI version mismatch: plugin v{version}, host v{} — rebuild the plugin",
            vis_api::VIS_ABI_VERSION
        ));
    }
    // SAFETY: symbol resolved by name; type matches `export_vis_plugin!`.
    let create: Symbol<CreateFn> = unsafe { lib.get(CREATE_SYMBOL) }.map_err(|e| e.to_string())?;
    // SAFETY: `create` returns a `*mut Box<dyn VisPlugin>` per the macro contract.
    let plugin = unsafe {
        let raw = create() as *mut Box<dyn VisPlugin>;
        *Box::from_raw(raw)
    };
    Ok((lib, plugin))
}
