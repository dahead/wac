//! Disk-loaded custom preset textures (`sampler_<name>` in MD2 shaders).
//! Resolves a texture root name against the configured search dirs
//! (case-insensitively, over the original's extension priority), decodes it
//! with `image`, and caches the uploaded wgpu texture across preset loads.
//! `rand00..rand15` roots pick a random image file, optionally filtered by a
//! filename prefix (the original's `PickRandomTexture`).

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;

use crate::blend::Rng;
use crate::hlsl::TexRef;

/// The original tries jpg first, then dds (unsupported here), png, tga, bmp.
const EXTS: &[&str] = &["jpg", "jpeg", "png", "tga", "bmp"];

/// Textures cached beyond this count are dropped wholesale (the original
/// evicts by age/size; presets rarely reference more than a handful).
const CACHE_CAP: usize = 32;

#[derive(Debug)]
pub struct LoadedTex {
    pub view: wgpu::TextureView,
    /// texsize uniform value (w, h, 1/w, 1/h).
    pub ts: [f32; 4],
}

#[derive(Debug)]
pub struct TexCache {
    dirs: Vec<PathBuf>,
    map: HashMap<String, Arc<LoadedTex>>,
    /// 1×1 black stand-in for missing files (D3D9's unbound-sampler black).
    missing: Option<Arc<LoadedTex>>,
}

impl Default for TexCache {
    fn default() -> Self {
        Self::new()
    }
}

impl TexCache {
    pub fn new() -> Self {
        Self {
            dirs: Vec::new(),
            map: HashMap::new(),
            missing: None,
        }
    }

    /// Set the search dirs (first hit wins). Clears the cache when changed.
    pub fn set_dirs(&mut self, dirs: Vec<PathBuf>) {
        if self.dirs != dirs {
            self.dirs = dirs;
            self.map.clear();
        }
    }

    /// Resolve and load `tex`, using `seed` for rand-slot picks (unique per
    /// preset load, so each load re-rolls like the original). Missing or
    /// undecodable files log a warning and bind black.
    pub fn get(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        tex: &TexRef,
        seed: u64,
    ) -> Arc<LoadedTex> {
        let path = if tex.root.starts_with("rand") && tex.root.len() == 6 {
            self.pick_random(tex.rand_prefix.as_deref(), seed)
        } else {
            self.find_file(&tex.root)
        };
        let Some(path) = path else {
            tracing::warn!(
                "milkdrop md2: custom texture {:?} not found in {:?}; binding black",
                tex.root,
                self.dirs
            );
            return self.missing_tex(device, queue);
        };
        let key = path.to_string_lossy().into_owned();
        if let Some(hit) = self.map.get(&key) {
            return hit.clone();
        }
        let loaded = match image::open(&path) {
            Ok(img) => {
                let rgba = img.to_rgba8();
                let (w, h) = rgba.dimensions();
                Arc::new(upload(device, queue, &key, w, h, &rgba))
            }
            Err(e) => {
                tracing::warn!("milkdrop md2: failed to decode {path:?}: {e}; binding black");
                return self.missing_tex(device, queue);
            }
        };
        if self.map.len() >= CACHE_CAP {
            self.map.clear();
        }
        self.map.insert(key, loaded.clone());
        loaded
    }

    /// First `<dir>/<root>.<ext>` across dirs then extensions, matching the
    /// filename case-insensitively (the original ran on a Windows FS).
    fn find_file(&self, root: &str) -> Option<PathBuf> {
        for dir in &self.dirs {
            let Ok(rd) = std::fs::read_dir(dir) else {
                continue;
            };
            let mut best: Option<(usize, PathBuf)> = None;
            for e in rd.flatten() {
                let p = e.path();
                let (Some(stem), Some(ext)) = (
                    p.file_stem().and_then(|s| s.to_str()),
                    p.extension().and_then(|s| s.to_str()),
                ) else {
                    continue;
                };
                if !stem.eq_ignore_ascii_case(root) {
                    continue;
                }
                let Some(rank) = EXTS.iter().position(|x| ext.eq_ignore_ascii_case(x)) else {
                    continue;
                };
                if best.as_ref().is_none_or(|(r, _)| rank < *r) {
                    best = Some((rank, p));
                }
            }
            if let Some((_, p)) = best {
                return Some(p);
            }
        }
        None
    }

    /// A random image file (optionally `prefix`-filtered, case-insensitive)
    /// from the first dir that has any — deterministic per `seed`.
    fn pick_random(&self, prefix: Option<&str>, seed: u64) -> Option<PathBuf> {
        for dir in &self.dirs {
            let Ok(rd) = std::fs::read_dir(dir) else {
                continue;
            };
            let mut files: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.extension()
                        .and_then(|s| s.to_str())
                        .is_some_and(|ext| EXTS.iter().any(|x| ext.eq_ignore_ascii_case(x)))
                })
                .filter(|p| {
                    prefix.is_none_or(|pre| {
                        p.file_stem().and_then(|s| s.to_str()).is_some_and(|s| {
                            s.len() >= pre.len() && s[..pre.len()].eq_ignore_ascii_case(pre)
                        })
                    })
                })
                .collect();
            if files.is_empty() {
                continue;
            }
            files.sort();
            let mut rng = Rng(seed | 1);
            let i = (rng.next_u64() % files.len() as u64) as usize;
            return Some(files.swap_remove(i));
        }
        None
    }

    fn missing_tex(&mut self, device: &wgpu::Device, queue: &wgpu::Queue) -> Arc<LoadedTex> {
        self.missing
            .get_or_insert_with(|| Arc::new(upload(device, queue, "md2 missing", 1, 1, &[0; 4])))
            .clone()
    }
}

fn upload(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &str,
    w: u32,
    h: u32,
    rgba: &[u8],
) -> LoadedTex {
    let tex = device.create_texture(&wgpu::TextureDescriptor {
        label: Some(label),
        size: wgpu::Extent3d {
            width: w,
            height: h,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba8Unorm,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    queue.write_texture(
        tex.as_image_copy(),
        rgba,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(4 * w),
            rows_per_image: Some(h),
        },
        tex.size(),
    );
    LoadedTex {
        view: tex.create_view(&wgpu::TextureViewDescriptor::default()),
        ts: [w as f32, h as f32, 1.0 / w as f32, 1.0 / h as f32],
    }
}
