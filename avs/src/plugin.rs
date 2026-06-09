//! The wac visualization-plugin entry point: an [`AvsPlugin`] implementing
//! [`vis_api::VisPlugin`]. It owns its own rendering — a `softbuffer` surface
//! over the host-provided window — exactly like the original AVS blitted its
//! own framebuffer. No use of wac's `render`/wgpu.

use std::num::NonZeroU32;
use std::path::PathBuf;
use std::time::Instant;

use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle,
    RawWindowHandle, WindowHandle,
};
use softbuffer::{Context, Surface};
use vis_api::{VisData, VisPlugin};

use crate::engine::AvsEngine;
use crate::preset;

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

/// The AVS visualization plugin.
pub struct AvsPlugin {
    engine: AvsEngine,
    // `_context` must outlive `surface`; both are dropped together in `quit`.
    surface: Option<Surface<DispWrap, WinWrap>>,
    _context: Option<Context<DispWrap>>,
    presets_dir: PathBuf,
    w: u32,
    h: u32,
    last: Instant,
}

impl std::fmt::Debug for AvsPlugin {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AvsPlugin")
            .field("w", &self.w)
            .field("h", &self.h)
            .finish_non_exhaustive()
    }
}

impl Default for AvsPlugin {
    fn default() -> Self {
        Self::new()
    }
}

impl AvsPlugin {
    pub fn new() -> Self {
        Self {
            engine: AvsEngine::new(1, 1),
            surface: None,
            _context: None,
            presets_dir: default_presets_dir(),
            w: 1,
            h: 1,
            last: Instant::now(),
        }
    }
}

/// `~/.config/wac/vis/avs/presets` (or the platform equivalent).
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
    base.unwrap_or_default().join("wac/vis/avs/presets")
}

impl VisPlugin for AvsPlugin {
    fn name(&self) -> &str {
        "AVS (Advanced Visualization Studio)"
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
        match Context::new(DispWrap(display)) {
            Ok(ctx) => {
                match Surface::new(&ctx, WinWrap(window)) {
                    Ok(mut surf) => {
                        let _ = surf.resize(
                            NonZeroU32::new(self.w).unwrap(),
                            NonZeroU32::new(self.h).unwrap(),
                        );
                        self.surface = Some(surf);
                        self._context = Some(ctx);
                    }
                    Err(e) => tracing::error!("avs: softbuffer surface: {e}"),
                }
            }
            Err(e) => tracing::error!("avs: softbuffer context: {e}"),
        }
        self.last = Instant::now();
    }

    fn resize(&mut self, width: u32, height: u32) {
        self.w = width.max(1);
        self.h = height.max(1);
        self.engine.resize(self.w as usize, self.h as usize);
        if let Some(surf) = &mut self.surface {
            let _ = surf.resize(
                NonZeroU32::new(self.w).unwrap(),
                NonZeroU32::new(self.h).unwrap(),
            );
        }
    }

    fn render(&mut self, data: &VisData) {
        let now = Instant::now();
        let dt = (now - self.last).as_secs_f64().min(0.1);
        self.last = now;
        let pixels = self.engine.render(data, dt);
        if let Some(surf) = &mut self.surface
            && let Ok(mut buf) = surf.buffer_mut()
        {
            let n = buf.len().min(pixels.len());
            buf[..n].copy_from_slice(&pixels[..n]);
            let _ = buf.present();
        }
    }

    fn presets(&self) -> Vec<String> {
        let mut out = Vec::new();
        if let Ok(rd) = std::fs::read_dir(&self.presets_dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("avs"))
                    && let Some(name) = p.file_name().and_then(|n| n.to_str())
                {
                    out.push(name.to_string());
                }
            }
        }
        out.sort();
        out
    }

    fn load_preset(&mut self, name: &str) -> bool {
        let path = self.presets_dir.join(name);
        match preset::load_file(&path) {
            Ok(list) => {
                self.engine.set_preset(list);
                true
            }
            Err(e) => {
                tracing::warn!("avs: failed to load preset {name}: {e}");
                false
            }
        }
    }

    fn quit(&mut self) {
        // Drop the surface (and its borrowed window handle) before the host
        // destroys the window.
        self.surface = None;
        self._context = None;
    }
}
