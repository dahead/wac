//! The wac visualization-plugin entry point: an [`AvsPlugin`] implementing
//! [`vis_api::VisPlugin`]. It owns its own rendering — a `softbuffer` surface
//! over the host-provided window — exactly like the original AVS blitted its
//! own framebuffer. No use of wac's `render`/wgpu.

use std::num::NonZeroU32;
use std::path::{Path, PathBuf};
use std::time::Instant;

use raw_window_handle::{
    DisplayHandle, HandleError, HasDisplayHandle, HasWindowHandle, RawDisplayHandle,
    RawWindowHandle, WindowHandle,
};
use softbuffer::{Context, Surface};
use vis_api::{VisData, VisInput, VisPlugin};

use crate::engine::AvsEngine;
use crate::{font, preset, seed};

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
    /// Sorted `.avs` paths relative to `presets_dir`, including subfolders
    /// (refreshed on `init`).
    preset_names: Vec<String>,
    /// Index into `preset_names` of the loaded preset, if any.
    current: Option<usize>,
    /// Whether the on-screen picker overlay is showing.
    picker_open: bool,
    /// Highlighted row in the picker.
    picker_sel: usize,
    /// xorshift64 state for `Random` (seeded from wall-clock on `init`).
    rng: u64,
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
            preset_names: Vec::new(),
            current: None,
            picker_open: false,
            picker_sel: 0,
            rng: 0x9E37_79B9_7F4A_7C15,
            w: 1,
            h: 1,
            last: Instant::now(),
        }
    }

    /// Re-scan `presets_dir` recursively for `.avs` files into `preset_names`
    /// (paths relative to `presets_dir`, sorted — subfolders let users keep
    /// preset packs organized). Depth-capped against symlink cycles.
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
                } else if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("avs"))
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

    /// Load the preset at `preset_names[i]`, updating `current`.
    fn load_index(&mut self, i: usize) {
        let Some(name) = self.preset_names.get(i).cloned() else {
            return;
        };
        let path = self.presets_dir.join(&name);
        match preset::load_file(&path) {
            Ok(list) => {
                self.engine.set_preset(list);
                self.current = Some(i);
            }
            Err(e) => tracing::warn!("avs: failed to load preset {name}: {e}"),
        }
    }

    /// Move the loaded preset by `delta` (wrapping).
    fn cycle(&mut self, delta: isize) {
        let n = self.preset_names.len();
        if n == 0 {
            return;
        }
        let cur = self.current.unwrap_or(0) as isize;
        let next = (cur + delta).rem_euclid(n as isize) as usize;
        self.load_index(next);
    }

    /// Load a random preset (different from the current one when possible).
    fn random(&mut self) {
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
        self.load_index(idx);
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
        // Seed the bundled presets on first run, then scan the directory.
        seed::seed_dir(&self.presets_dir);
        self.refresh_presets();
        // Perturb the RNG with wall-clock so `Random` differs between sessions.
        if let Ok(d) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
            self.rng ^= d.as_nanos() as u64 | 1;
        }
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
                Err(e) => tracing::error!("avs: softbuffer surface: {e}"),
            },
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
            if self.picker_open {
                draw_picker(
                    &mut buf,
                    self.w as usize,
                    self.h as usize,
                    &self.preset_names,
                    self.picker_sel,
                    self.current,
                );
            }
            let _ = buf.present();
        }
    }

    fn presets(&self) -> Vec<String> {
        self.preset_names.clone()
    }

    fn load_preset(&mut self, name: &str) -> bool {
        let path = self.presets_dir.join(name);
        match preset::load_file(&path) {
            Ok(list) => {
                self.engine.set_preset(list);
                self.current = self.preset_names.iter().position(|n| n == name);
                true
            }
            Err(e) => {
                tracing::warn!("avs: failed to load preset {name}: {e}");
                false
            }
        }
    }

    fn input(&mut self, ev: VisInput) {
        let n = self.preset_names.len();
        match ev {
            VisInput::Next => self.cycle(1),
            VisInput::Prev => self.cycle(-1),
            VisInput::Random => self.random(),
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
                self.load_index(self.picker_sel);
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
        // Drop the surface (and its borrowed window handle) before the host
        // destroys the window.
        self.surface = None;
        self._context = None;
    }
}

/// Scale each channel of a `0x00RRGGBB` pixel by `factor` in `0.0..=1.0`.
fn dim(p: u32, factor: f32) -> u32 {
    let r = ((p >> 16 & 0xff) as f32 * factor) as u32;
    let g = ((p >> 8 & 0xff) as f32 * factor) as u32;
    let b = ((p & 0xff) as f32 * factor) as u32;
    (r << 16) | (g << 8) | b
}

/// Fill an axis-aligned rectangle (clipped to the buffer) with `color`.
#[allow(clippy::too_many_arguments)]
fn fill_rect(buf: &mut [u32], w: usize, h: usize, x: i32, y: i32, rw: i32, rh: i32, color: u32) {
    for yy in y.max(0)..(y + rh).min(h as i32) {
        for xx in x.max(0)..(x + rw).min(w as i32) {
            buf[yy as usize * w + xx as usize] = color;
        }
    }
}

/// Draw the preset-picker overlay over the rendered frame: dim the background,
/// then list the preset names with the highlighted (`sel`) row and a marker on
/// the currently loaded (`current`) preset.
fn draw_picker(
    buf: &mut [u32],
    w: usize,
    h: usize,
    names: &[String],
    sel: usize,
    current: Option<usize>,
) {
    // Dim the live frame so the text reads clearly.
    for p in buf.iter_mut() {
        *p = dim(*p, 0.30);
    }

    let scale = 2usize;
    let row_h = (font::GLYPH_H * scale + 6) as i32;
    let pad = 14i32;
    let x0 = pad;
    let mut y = pad;

    font::draw_text(buf, w, h, x0, y, "PRESETS", 0x00FF_FFFF, scale);
    font::draw_text(
        buf,
        w,
        h,
        x0,
        y + row_h,
        "up/down select  enter load  <- -> cycle  tab close",
        0x0080_8080,
        1,
    );
    y += row_h + row_h;

    if names.is_empty() {
        font::draw_text(buf, w, h, x0, y, "(no presets found)", 0x00C0_C0C0, scale);
        return;
    }

    // Window the list so `sel` stays visible if it ever exceeds the height.
    let visible = (((h as i32 - y) / row_h).max(1)) as usize;
    let first = sel.saturating_sub(visible.saturating_sub(1) / 2);
    let first = first.min(names.len().saturating_sub(visible));

    for (row, (i, name)) in names
        .iter()
        .enumerate()
        .skip(first)
        .take(visible)
        .enumerate()
    {
        let ry = y + row as i32 * row_h;
        if i == sel {
            fill_rect(
                buf,
                w,
                h,
                x0 - 6,
                ry - 3,
                (w as i32 - 2 * x0 + 12).max(0),
                row_h,
                0x0028_3848,
            );
        }
        let label = name.strip_suffix(".avs").unwrap_or(name);
        let loaded = Some(i) == current;
        let prefix = if loaded { "> " } else { "  " };
        let color = if i == sel {
            0x00FF_FFFF
        } else if loaded {
            0x0060_FF90
        } else {
            0x00B0_B0B0
        };
        font::draw_text(buf, w, h, x0, ry, &format!("{prefix}{label}"), color, scale);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preset_scan_recurses_into_subfolders() {
        let dir = std::env::temp_dir().join(format!("wac-avs-scan-{}", std::process::id()));
        let sub = dir.join("pack/deep");
        std::fs::create_dir_all(&sub).unwrap();
        std::fs::write(dir.join("b.avs"), b"x").unwrap();
        std::fs::write(dir.join("a.AVS"), b"x").unwrap(); // case-insensitive ext
        std::fs::write(dir.join("skip.txt"), b"x").unwrap();
        std::fs::write(sub.join("c.avs"), b"x").unwrap();

        let mut p = AvsPlugin::new();
        p.presets_dir = dir.clone();
        p.refresh_presets();
        std::fs::remove_dir_all(&dir).unwrap();

        assert_eq!(
            p.preset_names,
            vec![
                "a.AVS".to_string(),
                "b.avs".to_string(),
                format!("pack{0}deep{0}c.avs", std::path::MAIN_SEPARATOR),
            ]
        );
    }
}
