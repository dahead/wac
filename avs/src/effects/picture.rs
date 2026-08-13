//! **Picture** (`r_picture`): blit an image file over the framebuffer,
//! stretched to the window (optionally preserving aspect on one axis, black
//! bars elsewhere), with replace/additive/50-50 blending and an "on beat"
//! adaptive mode that goes additive during a beat's persist window and 50/50
//! otherwise.
//!
//! The original resolves names against the AVS directory and only reads BMP
//! (GDI `LoadImage`); we resolve against the preset file's directory and
//! accept BMP/PNG/JPEG via the `image` crate. The stretch is nearest-neighbour
//! (`COLORONCOLOR`), cached per window size like the original's `hb2` bitmap.

use std::path::Path;

use crate::blend::{Blend, blend_pixel};
use crate::effect::{Effect, Frame, RenderOut};
use crate::framebuffer::Framebuffer;

/// Picture (`r_picture`).
pub struct Picture {
    pub(crate) enabled: bool,
    /// Additive blend.
    pub(crate) blend: bool,
    /// 50/50 blend.
    pub(crate) blendavg: bool,
    /// "On beat": additive while a beat's persist window runs, 50/50 after.
    pub(crate) adapt: bool,
    /// Frames the on-beat window stays open.
    pub(crate) persist: i32,
    /// Preserve the source aspect ratio…
    pub(crate) ratio: bool,
    /// …fitting the width (0: bars top/bottom) or the height (else: bars at
    /// the sides).
    pub(crate) axis_ratio: i32,
    /// Decoded source pixels (`None` when the file was missing/undecodable —
    /// the effect is then inert, like the original with no bitmap).
    pub(crate) image: Option<(usize, usize, Vec<u32>)>,
    scaled: Vec<u32>,
    size: (usize, usize),
    persist_count: i32,
}

impl std::fmt::Debug for Picture {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Picture")
            .field("loaded", &self.image.is_some())
            .finish_non_exhaustive()
    }
}

impl Default for Picture {
    fn default() -> Self {
        Self {
            enabled: true,
            blend: false,
            blendavg: true,
            adapt: false,
            persist: 6,
            ratio: false,
            axis_ratio: 0,
            image: None,
            scaled: Vec::new(),
            size: (0, 0),
            persist_count: 0,
        }
    }
}

impl Picture {
    /// Parse the `r_picture` config: 5 ints, a NUL-terminated file name, then
    /// ratio + axis. The image loads from `dir` (the preset's directory).
    pub fn from_config(cfg: &[u8], dir: Option<&Path>) -> Self {
        let mut ints = super::cfg_ints(cfg);
        let mut next = |d: i32| ints.next().unwrap_or(d);
        let enabled = next(1) != 0;
        let blend = next(0) != 0;
        let blendavg = next(1) != 0;
        let adapt = next(0) != 0;
        let persist = next(6);
        // The name starts right after the 5 ints, NUL-terminated.
        let rest = cfg.get(20..).unwrap_or(&[]);
        let name_end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
        let name = String::from_utf8_lossy(&rest[..name_end]).into_owned();
        let mut tail = super::cfg_ints(rest.get(name_end + 1..).unwrap_or(&[]));
        let ratio = tail.next().unwrap_or(0) != 0;
        let axis_ratio = tail.next().unwrap_or(0);
        let image = if name.is_empty() {
            None
        } else {
            dir.and_then(|d| load_image(&d.join(&name)))
        };
        Self {
            enabled,
            blend,
            blendavg,
            adapt,
            persist,
            ratio,
            axis_ratio,
            image,
            ..Self::default()
        }
    }

    /// Nearest-neighbour stretch of the source into a `w`×`h` buffer, black
    /// outside the aspect-preserved rect (the original's `StretchBlt` +
    /// `Rectangle` clear on `hb2`, redone only when the window size changes).
    fn rescale(&mut self, w: usize, h: usize) {
        self.size = (w, h);
        self.scaled.clear();
        self.scaled.resize(w * h, 0);
        let Some((iw, ih, src)) = &self.image else {
            return;
        };
        let (iw, ih) = (*iw, *ih);
        let (mut fw, mut fh) = (w as i32, h as i32);
        let (mut sx0, mut sy0) = (0i32, 0i32);
        if self.ratio && iw > 0 && ih > 0 {
            if self.axis_ratio == 0 {
                fh = (ih * w / iw) as i32;
                sy0 = (h as i32) / 2 - fh / 2;
            } else {
                fw = (iw * h / ih) as i32;
                sx0 = (w as i32) / 2 - fw / 2;
            }
        }
        if fw <= 0 || fh <= 0 {
            return;
        }
        for dy in 0..fh {
            let y = sy0 + dy;
            if y < 0 || y >= h as i32 {
                continue;
            }
            let sy = (dy as usize * ih / fh as usize).min(ih - 1);
            for dx in 0..fw {
                let x = sx0 + dx;
                if x < 0 || x >= w as i32 {
                    continue;
                }
                let sx = (dx as usize * iw / fw as usize).min(iw - 1);
                self.scaled[y as usize * w + x as usize] = src[sy * iw + sx];
            }
        }
    }
}

/// Decode an image file into `0x00RRGGBB` pixels. Errors return `None` (the
/// original silently shows nothing when the bitmap can't be loaded).
fn load_image(path: &Path) -> Option<(usize, usize, Vec<u32>)> {
    let img = image::open(path).ok()?.into_rgb8();
    let (w, h) = (img.width() as usize, img.height() as usize);
    let px = img
        .pixels()
        .map(|p| (p.0[0] as u32) << 16 | (p.0[1] as u32) << 8 | p.0[2] as u32)
        .collect();
    Some((w, h, px))
}

impl Effect for Picture {
    fn name(&self) -> &str {
        "Picture"
    }

    fn render(&mut self, f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        if !self.enabled || self.image.is_none() {
            return RenderOut::NoSwap;
        }
        let (w, h) = (fb.w, fb.h);
        if self.size != (w, h) {
            self.rescale(w, h);
        }

        if f.is_beat {
            self.persist_count = self.persist;
        } else if self.persist_count > 0 {
            self.persist_count -= 1;
        }

        let mode = if self.blend || (self.adapt && (f.is_beat || self.persist_count > 0)) {
            Some(Blend::Additive)
        } else if self.blendavg || self.adapt {
            Some(Blend::FiftyFifty)
        } else {
            None
        };
        match mode {
            Some(m) => {
                for (d, &s) in fb.current.iter_mut().zip(self.scaled.iter()) {
                    *d = blend_pixel(m, *d, s);
                }
            }
            None => fb.current.copy_from_slice(&self.scaled),
        }
        RenderOut::NoSwap
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vis_api::VisData;

    fn run(e: &mut Picture, fb: &mut Framebuffer, beat: bool) {
        let data = VisData::default();
        let f = Frame {
            data: &data,
            is_beat: beat,
            frame: 0,
            time: 0.0,
        };
        e.render(&f, fb);
    }

    /// A 2×2 test card: red, green / blue, white.
    fn card() -> Option<(usize, usize, Vec<u32>)> {
        Some((2, 2, vec![0xFF0000, 0x00FF00, 0x0000FF, 0xFFFFFF]))
    }

    #[test]
    fn stretches_to_fill_without_ratio() {
        let mut p = Picture {
            image: card(),
            blendavg: false,
            ..Picture::default()
        };
        let mut fb = Framebuffer::new(8, 8);
        run(&mut p, &mut fb, false);
        assert_eq!(fb.current[0], 0xFF0000); // top-left quadrant red
        assert_eq!(fb.current[7], 0x00FF00); // top-right green
        assert_eq!(fb.current[7 * 8], 0x0000FF); // bottom-left blue
        assert_eq!(fb.current[63], 0xFFFFFF); // bottom-right white
    }

    #[test]
    fn ratio_letterboxes_with_black_bars() {
        // 2×2 source into 8×4 with X-axis ratio: final_height = 2*8/2 = 8 > 4?
        // Use a wide window so bars land top/bottom: 8 wide, 16 tall.
        let mut p = Picture {
            image: card(),
            blendavg: false,
            ratio: true,
            axis_ratio: 0,
            ..Picture::default()
        };
        let mut fb = Framebuffer::new(8, 16);
        fb.fill(0x123456);
        run(&mut p, &mut fb, false);
        // final_height = 2*8/2 = 8, start = 16/2 - 8/2 = 4: rows 0..4 black.
        assert_eq!(fb.current[0], 0);
        assert_eq!(fb.current[3 * 8], 0);
        assert_eq!(fb.current[4 * 8], 0xFF0000); // image starts here
        assert_eq!(fb.current[15 * 8], 0); // bottom bar
    }

    #[test]
    fn adapt_goes_additive_on_beat_then_average() {
        let mut p = Picture {
            image: Some((1, 1, vec![0x101010])),
            blendavg: false,
            adapt: true,
            persist: 2,
            ..Picture::default()
        };
        let mut fb = Framebuffer::new(2, 2);
        fb.fill(0x202020);
        run(&mut p, &mut fb, true); // beat: additive
        assert_eq!(fb.current[0], 0x303030);
        let mut fb2 = Framebuffer::new(2, 2);
        fb2.fill(0x202020);
        // Persist decrements *before* the check (as in the original), so
        // persist=2 keeps one extra additive frame after the beat.
        run(&mut p, &mut fb2, false);
        assert_eq!(fb2.current[0], 0x303030);
        run(&mut p, &mut fb2, false); // expired: 50/50
        assert_eq!(
            fb2.current[0],
            (0x303030 >> 1 & 0x7F7F7F) + (0x101010 >> 1 & 0x7F7F7F)
        );
    }

    #[test]
    fn missing_image_is_inert() {
        let mut p = Picture::from_config(&[1, 0, 0, 0], None);
        let mut fb = Framebuffer::new(4, 4);
        fb.fill(0xABCDEF & 0xFFFFFF);
        run(&mut p, &mut fb, false);
        assert!(fb.current.iter().all(|&px| px == 0xABCDEF));
    }
}
