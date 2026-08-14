//! The wac visualization-plugin entry point: a [`MilkPlugin`] implementing
//! [`vis_api::VisPlugin`], presenting the engine's framebuffer through a
//! `softbuffer` surface over the host-provided window (same shape as the AVS
//! plugin, including the Tab on-screen preset picker — picker loads use the
//! user soft-cut blend, so choosing a preset crossfades like a manual cycle).

use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::time::Instant;

use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle,
    RawWindowHandle, WindowHandle,
};
use softbuffer::{Context, Surface};
use vis_api::{VisData, VisInput, VisPlugin};

use crate::engine::{self, MilkEngine};
use crate::gpu::GpuRenderer;
use crate::{preset, seed};

/// Owns a [`RawWindowHandle`] and hands out borrowed [`WindowHandle`]s. Valid
/// only while the host's window lives — guaranteed by the [`VisPlugin`] contract.
struct WinWrap(RawWindowHandle);
impl HasWindowHandle for WinWrap {
    fn window_handle(&self) -> Result<WindowHandle<'_>, HandleError> {
        // SAFETY: the host guarantees the window outlives this plugin and calls
        // `quit` (dropping our surface) before destroying it.
        Ok(unsafe { WindowHandle::borrow_raw(self.0) })
    }
}

struct DispWrap(RawDisplayHandle);
impl HasDisplayHandle for DispWrap {
    fn display_handle(&self) -> Result<DisplayHandle<'_>, HandleError> {
        // SAFETY: as above — the display outlives the plugin.
        Ok(unsafe { DisplayHandle::borrow_raw(self.0) })
    }
}

/// The MilkDrop visualization plugin.
pub struct MilkPlugin {
    engine: MilkEngine,
    /// The wgpu backend (preferred; needed for MilkDrop 2 shaders).
    gpu: Option<GpuRenderer>,
    /// Reused scratch the picker overlay is drawn into on the GPU path.
    overlay_scratch: Vec<u32>,
    // CPU fallback: `_context` must outlive `surface`; both drop in `quit`.
    surface: Option<Surface<DispWrap, WinWrap>>,
    _context: Option<Context<DispWrap>>,
    presets_dir: PathBuf,
    /// Sorted `.milk` paths relative to `presets_dir` (refreshed on `init`).
    preset_names: Vec<String>,
    /// Index into `preset_names` of the loaded preset, if any.
    current: Option<usize>,
    /// Whether the on-screen picker overlay is showing.
    picker_open: bool,
    /// Highlighted row in the picker.
    picker_sel: usize,
    /// xorshift64 state for `Random` (perturbed by wall-clock on `init`).
    rng: u64,
    /// Preset-name toast shown after a switch: `(label, shown_at)`.
    toast: Option<(String, Instant)>,
    w: u32,
    h: u32,
    last: Instant,
}

impl std::fmt::Debug for MilkPlugin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("MilkPlugin")
            .field("w", &self.w)
            .field("h", &self.h)
            .finish_non_exhaustive()
    }
}

impl Default for MilkPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl MilkPlugin {
    pub fn new() -> Self {
        Self {
            engine: MilkEngine::new(1, 1),
            gpu: None,
            overlay_scratch: Vec::new(),
            surface: None,
            _context: None,
            presets_dir: default_presets_dir(),
            preset_names: Vec::new(),
            current: None,
            picker_open: false,
            picker_sel: 0,
            rng: 0x2545_F491_4F6C_DD1D,
            toast: None,
            w: 1,
            h: 1,
            last: Instant::now(),
        }
    }

    /// Re-scan `presets_dir` recursively for `.milk` files (relative paths,
    /// sorted). Depth-capped against symlink cycles.
    fn refresh_presets(&mut self) {
        fn walk(dir: &Path, base: &Path, depth: u32, names: &mut Vec<String>) {
            if depth > 8 {
                return;
            }
            let Ok(rd) = std::fs::read_dir(dir) else {
                return;
            };
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, base, depth + 1, names);
                } else if p
                    .extension()
                    .is_some_and(|x| x.eq_ignore_ascii_case("milk"))
                    && let Ok(rel) = p.strip_prefix(base)
                    && let Some(name) = rel.to_str()
                {
                    names.push(name.to_string());
                }
            }
        }
        let mut names = Vec::new();
        walk(&self.presets_dir, &self.presets_dir, 0, &mut names);
        names.sort();
        self.preset_names = names;
    }

    /// Load the preset at `preset_names[i]`, soft-cutting over `blend_time`
    /// seconds (0 = hard cut), updating `current`.
    fn load_index(&mut self, i: usize, blend_time: f64) {
        let Some(name) = self.preset_names.get(i).cloned() else {
            return;
        };
        let path = self.presets_dir.join(&name);
        // Lossy: plenty of real presets carry Latin-1 bytes in comments/names.
        match std::fs::read(&path).map(|b| String::from_utf8_lossy(&b).into_owned()) {
            Ok(text) => match self
                .engine
                .set_preset_blended(preset::parse(&text), blend_time)
            {
                Ok(()) => {
                    self.current = Some(i);
                    // Keep the picker highlight on the loaded preset, and
                    // flash the name so hotkey switches have visible feedback.
                    if self.picker_open {
                        self.picker_sel = i;
                    }
                    self.toast = Some((toast_label(&name), Instant::now()));
                }
                Err(e) => tracing::warn!("milkdrop: preset {name} failed to compile: {e}"),
            },
            Err(e) => tracing::warn!("milkdrop: failed to read preset {name}: {e}"),
        }
    }

    /// Move the loaded preset by `delta` (wrapping), with the user soft cut.
    fn cycle(&mut self, delta: isize) {
        let n = self.preset_names.len();
        if n == 0 {
            return;
        }
        let cur = self.current.unwrap_or(0) as isize;
        let next = (cur + delta).rem_euclid(n as isize) as usize;
        self.load_index(next, engine::BLEND_TIME_USER);
    }

    /// Load a random preset (different from the current one when possible).
    fn random(&mut self, blend_time: f64) {
        let n = self.preset_names.len();
        if n == 0 {
            return;
        }
        // xorshift64
        self.rng ^= self.rng << 13;
        self.rng ^= self.rng >> 7;
        self.rng ^= self.rng << 17;
        let mut idx = (self.rng % n as u64) as usize;
        if n > 1 && Some(idx) == self.current {
            idx = (idx + 1) % n;
        }
        self.load_index(idx, blend_time);
    }
}

/// Toast label for a preset filename (drops the `.milk` suffix).
fn toast_label(name: &str) -> String {
    name.strip_suffix(".milk").unwrap_or(name).to_string()
}

/// Custom-texture (`sampler_<name>`) search dirs: a `textures/` dir beside
/// the presets dir (the original's `<milkdrop2>/textures`), one inside it,
/// then the presets dir itself (the original's preset-dir fallback).
pub fn texture_dirs(presets_dir: &Path) -> Vec<PathBuf> {
    let mut dirs = Vec::new();
    if let Some(parent) = presets_dir.parent() {
        dirs.push(parent.join("textures"));
    }
    dirs.push(presets_dir.join("textures"));
    dirs.push(presets_dir.to_path_buf());
    dirs
}

/// `~/.config/wac/vis/milkdrop/presets` (or the platform equivalent).
fn default_presets_dir() -> PathBuf {
    let base = if cfg!(windows) {
        std::env::var_os("APPDATA").map(PathBuf::from)
    } else if cfg!(target_os = "macos") {
        std::env::var_os("HOME").map(|h| PathBuf::from(h).join("Library/Application Support"))
    } else {
        std::env::var_os("XDG_CONFIG_HOME")
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".config")))
    };
    base.unwrap_or_default().join("wac/vis/milkdrop/presets")
}

impl VisPlugin for MilkPlugin {
    fn name(&self) -> &str {
        "MilkDrop"
    }

    fn init(
        &mut self,
        window: RawWindowHandle,
        display: RawDisplayHandle,
        width: u32,
        height: u32,
    ) {
        self.w = width.max(1);
        self.h = height.max(1);
        self.engine.resize(self.w as usize, self.h as usize);
        seed::seed_dir(&self.presets_dir);
        self.refresh_presets();
        if let Ok(d) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
            self.rng ^= d.as_nanos() as u64 | 1;
            self.engine.seed_rng(d.as_nanos() as u64);
        }
        // Start on the first preset from disk (the engine boots on the
        // built-in copy of the first bundled one anyway).
        if !self.preset_names.is_empty() {
            self.load_index(0, 0.0);
        }
        // Prefer the GPU backend (required for MilkDrop 2 shaders); fall back
        // to softbuffer when no adapter/surface exists or WAC_MILK_NOGPU=1.
        if std::env::var_os("WAC_MILK_NOGPU").is_none() {
            match GpuRenderer::new(window, display, self.w, self.h) {
                Ok(mut gpu) => {
                    gpu.set_texture_dirs(texture_dirs(&self.presets_dir));
                    self.gpu = Some(gpu);
                }
                Err(e) => tracing::warn!("milkdrop: gpu init failed ({e}); using CPU"),
            }
        }
        if self.gpu.is_none() {
            match Context::new(DispWrap(display)) {
                Ok(ctx) => match Surface::new(&ctx, WinWrap(window)) {
                    Ok(mut surf) => {
                        let _ = surf.resize(
                            NonZeroU32::new(self.w).unwrap(),
                            NonZeroU32::new(self.h).unwrap(),
                        );
                        self.surface = Some(surf);
                        self._context = Some(ctx);
                    }
                    Err(e) => tracing::error!("milkdrop: softbuffer surface: {e}"),
                },
                Err(e) => tracing::error!("milkdrop: softbuffer context: {e}"),
            }
        }
        self.last = Instant::now();
    }

    fn resize(&mut self, width: u32, height: u32) {
        self.w = width.max(1);
        self.h = height.max(1);
        self.engine.resize(self.w as usize, self.h as usize);
        if let Some(gpu) = &mut self.gpu {
            gpu.resize(self.w, self.h);
        }
        if let Some(surf) = &mut self.surface {
            let _ = surf.resize(
                NonZeroU32::new(self.w).unwrap(),
                NonZeroU32::new(self.h).unwrap(),
            );
        }
    }

    fn render(&mut self, data: &VisData) {
        // The engine requests timed/hard cuts; the load happens here (the
        // presets live on disk). Deferred while the picker is open so the
        // list doesn't shift under the user — the cut stays queued in the
        // engine and fires when the picker closes.
        if !self.picker_open
            && let Some(blend_time) = self.engine.take_pending_cut()
        {
            self.random(blend_time);
        }
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f64().min(0.1);
        self.last = now;
        if self
            .toast
            .as_ref()
            .is_some_and(|(_, t0)| t0.elapsed().as_secs_f32() >= vis_api::overlay::TOAST_SECS)
        {
            self.toast = None;
        }
        if let Some(gpu) = &mut self.gpu {
            let plan = self.engine.plan(data, dt);
            let scratch = (self.w as usize, self.h as usize);
            // `(pixels, dim)` — the picker dims the whole frame, the toast
            // composites content-only.
            let overlay: Option<(&[u32], bool)> = if self.picker_open {
                self.overlay_scratch.clear();
                self.overlay_scratch.resize(scratch.0 * scratch.1, 0);
                vis_api::overlay::draw_picker(
                    &mut self.overlay_scratch,
                    scratch.0,
                    scratch.1,
                    &self.preset_names,
                    self.picker_sel,
                    self.current,
                    ".milk",
                );
                Some((self.overlay_scratch.as_slice(), true))
            } else if let Some((text, _)) = &self.toast {
                self.overlay_scratch.clear();
                self.overlay_scratch.resize(scratch.0 * scratch.1, 0);
                vis_api::overlay::draw_toast(&mut self.overlay_scratch, scratch.0, scratch.1, text);
                Some((self.overlay_scratch.as_slice(), false))
            } else {
                None
            };
            let (pre, post) = self.engine.lists();
            gpu.render(&plan, pre, post, overlay);
            return;
        }
        let pixels = self.engine.render(data, dt);
        if let Some(surf) = &mut self.surface
            && let Ok(mut buf) = surf.buffer_mut()
        {
            let n = buf.len().min(pixels.len());
            buf[..n].copy_from_slice(&pixels[..n]);
            if self.picker_open {
                vis_api::overlay::draw_picker(
                    &mut buf,
                    self.w as usize,
                    self.h as usize,
                    &self.preset_names,
                    self.picker_sel,
                    self.current,
                    ".milk",
                );
            } else if let Some((text, _)) = &self.toast {
                vis_api::overlay::draw_toast(&mut buf, self.w as usize, self.h as usize, text);
            }
            let _ = buf.present();
        }
    }

    fn presets(&self) -> Vec<String> {
        self.preset_names.clone()
    }

    fn load_preset(&mut self, name: &str) -> bool {
        let path = self.presets_dir.join(name);
        match std::fs::read(&path).map(|b| String::from_utf8_lossy(&b).into_owned()) {
            Ok(text) => match self.engine.set_preset(preset::parse(&text)) {
                Ok(()) => {
                    self.current = self.preset_names.iter().position(|n| n == name);
                    self.toast = Some((toast_label(name), Instant::now()));
                    true
                }
                Err(e) => {
                    tracing::warn!("milkdrop: preset {name} failed to compile: {e}");
                    false
                }
            },
            Err(e) => {
                tracing::warn!("milkdrop: failed to read preset {name}: {e}");
                false
            }
        }
    }

    fn input(&mut self, ev: VisInput) {
        let n = self.preset_names.len();
        match ev {
            VisInput::Next => self.cycle(1),
            VisInput::Prev => self.cycle(-1),
            VisInput::Random => self.random(engine::BLEND_TIME_USER),
            VisInput::TogglePicker => {
                self.picker_open = !self.picker_open;
                if self.picker_open {
                    self.picker_sel = self.current.unwrap_or(0).min(n.saturating_sub(1));
                }
            }
            VisInput::NavUp if self.picker_open && n > 0 => {
                self.picker_sel = (self.picker_sel + n - 1) % n;
            }
            VisInput::NavDown if self.picker_open && n > 0 => {
                self.picker_sel = (self.picker_sel + 1) % n;
            }
            VisInput::Confirm if self.picker_open => {
                self.load_index(self.picker_sel, engine::BLEND_TIME_USER);
                self.picker_open = false;
            }
            VisInput::Cancel => self.picker_open = false,
            _ => {}
        }
    }

    fn picker_open(&self) -> bool {
        self.picker_open
    }

    fn current_preset(&self) -> Option<String> {
        self.current.and_then(|i| self.preset_names.get(i).cloned())
    }

    fn quit(&mut self) {
        // Drop the surfaces (and their borrowed window handles) before the
        // host destroys the window.
        self.gpu = None;
        self.surface = None;
        self._context = None;
    }
}
