//! **Render / AVI** (`r_avi`): play an AVI clip stretched over the
//! framebuffer, with replace/additive/50-50 blending, an "on beat" adaptive
//! mode with a persist window, and a ms-per-frame speed throttle.
//!
//! The original resolved names against the AVS directory and decoded through
//! Video for Windows; we resolve against the preset file's directory (like
//! Picture) and decode with the pure-Rust demuxer/codecs in [`crate::avi`].
//! The speed throttle only gates frame *advance* — the current frame keeps
//! blending into every rendered frame, as in the original (which replayed its
//! cached `old_image`).

use std::path::Path;

use crate::avi::AviVideo;
use crate::blend::{Blend, blend_pixel};
use crate::effect::{Effect, Frame, RenderOut};
use crate::framebuffer::Framebuffer;

/// Render / AVI (`r_avi`).
pub struct Avi {
    pub(crate) enabled: bool,
    /// Additive blend.
    pub(crate) blend: bool,
    /// 50/50 blend.
    pub(crate) blendavg: bool,
    /// "On beat": additive while a beat's persist window runs, 50/50 after.
    pub(crate) adapt: bool,
    /// Frames the on-beat window stays open (0..=32, default 6).
    pub(crate) persist: i32,
    /// Minimum milliseconds between frame advances (0..=1000).
    pub(crate) speed: u32,
    pub(crate) video: Option<AviVideo>,
    frame_idx: usize,
    /// When the clip last advanced, in ms of [`Frame::time`] (the original's
    /// `lastspeed` `GetTickCount` stamp).
    last_advance: f64,
    started: bool,
    /// Current clip frame stretched to the window (the original's
    /// `old_image`).
    scaled: Vec<u32>,
    size: (usize, usize),
    persist_count: i32,
}

impl std::fmt::Debug for Avi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Avi")
            .field("loaded", &self.video.is_some())
            .finish_non_exhaustive()
    }
}

impl Default for Avi {
    fn default() -> Self {
        Self {
            enabled: true,
            blend: false,
            blendavg: true,
            adapt: false,
            persist: 6,
            speed: 0,
            video: None,
            frame_idx: 0,
            last_advance: 0.0,
            started: false,
            scaled: Vec::new(),
            size: (0, 0),
            persist_count: 0,
        }
    }
}

impl Avi {
    /// Parse the `r_avi` config: 3 ints, a NUL-terminated file name, then
    /// 3 more ints. The clip loads from `dir` (the preset's directory).
    pub fn from_config(cfg: &[u8], dir: Option<&Path>) -> Self {
        let mut ints = super::cfg_ints(cfg);
        let mut next = |d: i32| ints.next().unwrap_or(d);
        let enabled = next(1) != 0;
        let blend = next(0) != 0;
        let blendavg = next(1) != 0;
        let rest = cfg.get(12..).unwrap_or(&[]);
        let name_end = rest.iter().position(|&b| b == 0).unwrap_or(rest.len());
        let name = String::from_utf8_lossy(&rest[..name_end]).into_owned();
        let mut tail = super::cfg_ints(rest.get(name_end + 1..).unwrap_or(&[]));
        let adapt = tail.next().unwrap_or(0) != 0;
        let persist = tail.next().unwrap_or(6);
        let speed = tail.next().unwrap_or(0).clamp(0, 1000) as u32;
        let video = if name.is_empty() {
            None
        } else {
            dir.and_then(|d| AviVideo::open(&d.join(&name)))
        };
        Self {
            enabled,
            blend,
            blendavg,
            adapt,
            persist,
            speed,
            video,
            ..Self::default()
        }
    }

    /// Nearest-neighbour stretch of the clip frame to the window (the
    /// original's `DrawDibDraw` scale into `hBitmapDC`).
    fn rescale(&mut self, src: &[u32], sw: usize, sh: usize, w: usize, h: usize) {
        self.size = (w, h);
        self.scaled.clear();
        self.scaled.resize(w * h, 0);
        if sw == 0 || sh == 0 {
            return;
        }
        for dy in 0..h {
            let sy = (dy * sh / h).min(sh - 1);
            let row = &src[sy * sw..];
            for dx in 0..w {
                self.scaled[dy * w + dx] = row[(dx * sw / w).min(sw - 1)];
            }
        }
    }
}

impl Effect for Avi {
    fn name(&self) -> &str {
        "AVI"
    }

    fn render(&mut self, f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let Some(video) = self.video.as_mut() else {
            return RenderOut::NoSwap;
        };
        if !self.enabled || video.is_empty() {
            return RenderOut::NoSwap;
        }
        let (w, h) = (fb.w, fb.h);

        let now_ms = f.time * 1000.0;
        let advance = !self.started || now_ms >= self.last_advance + self.speed as f64;
        if advance || self.size != (w, h) {
            if advance {
                self.last_advance = now_ms;
                self.started = true;
                self.frame_idx %= video.len();
            }
            // On a pure window resize this re-stretches the current frame
            // (`frame()` returns the cached image for a repeated index).
            let idx = if advance {
                let i = self.frame_idx;
                self.frame_idx += 1;
                i
            } else {
                self.frame_idx.saturating_sub(1)
            };
            let (sw, sh) = (video.w, video.h);
            let src = video.frame(idx).to_vec();
            self.rescale(&src, sw, sh, w, h);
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

    fn run(e: &mut Avi, fb: &mut Framebuffer, time: f64, beat: bool) {
        let data = VisData::default();
        let f = Frame {
            data: &data,
            is_beat: beat,
            frame: 0,
            time,
        };
        e.render(&f, fb);
    }

    /// Build a 2-frame uncompressed 8-bpp AVI: frame 0 all palette index 1
    /// (red), frame 1 all index 2 (green), 4×4 pixels.
    fn tiny_avi() -> Vec<u8> {
        let mut strf = Vec::new();
        // BITMAPINFOHEADER
        strf.extend_from_slice(&40u32.to_le_bytes());
        strf.extend_from_slice(&4i32.to_le_bytes()); // width
        strf.extend_from_slice(&4i32.to_le_bytes()); // height
        strf.extend_from_slice(&1u16.to_le_bytes());
        strf.extend_from_slice(&8u16.to_le_bytes()); // bpp
        strf.extend_from_slice(&0u32.to_le_bytes()); // BI_RGB
        strf.extend_from_slice(&[0u8; 20]); // sizeimage..clrimportant
        // Palette: 0 black, 1 red, 2 green (RGBQUAD = B,G,R,0).
        strf.extend_from_slice(&[0, 0, 0, 0, 0, 0, 255, 0, 0, 255, 0, 0]);

        let chunk = |id: &[u8; 4], body: &[u8]| {
            let mut v = Vec::from(*id);
            v.extend_from_slice(&(body.len() as u32).to_le_bytes());
            v.extend_from_slice(body);
            if body.len() & 1 == 1 {
                v.push(0);
            }
            v
        };
        let list = |kind: &[u8; 4], body: &[u8]| {
            let mut inner = Vec::from(*kind);
            inner.extend_from_slice(body);
            chunk(b"LIST", &inner)
        };

        let mut strh = Vec::from(*b"vids");
        strh.resize(56, 0);
        let strl = list(
            b"strl",
            &[chunk(b"strh", &strh), chunk(b"strf", &strf)].concat(),
        );
        let hdrl = list(b"hdrl", &[chunk(b"avih", &[0u8; 56]), strl].concat());
        let movi = list(
            b"movi",
            &[chunk(b"00db", &[1u8; 16]), chunk(b"00db", &[2u8; 16])].concat(),
        );

        let mut body = Vec::from(*b"AVI ");
        body.extend_from_slice(&hdrl);
        body.extend_from_slice(&movi);
        chunk(b"RIFF", &body)
    }

    #[test]
    fn demuxes_and_decodes_raw_frames() {
        let mut v = AviVideo::parse(tiny_avi()).expect("parses");
        assert_eq!((v.w, v.h, v.len()), (4, 4, 2));
        assert!(v.frame(0).iter().all(|&p| p == 0xFF0000));
        assert!(v.frame(1).iter().all(|&p| p == 0x00FF00));
        // Wrap back to 0: replays from the start.
        assert!(v.frame(0).iter().all(|&p| p == 0xFF0000));
    }

    #[test]
    fn replace_blend_and_speed_throttle() {
        let mut a = Avi {
            video: AviVideo::parse(tiny_avi()),
            blendavg: false,
            speed: 100,
            ..Avi::default()
        };
        let mut fb = Framebuffer::new(8, 8);
        run(&mut a, &mut fb, 0.0, false);
        assert!(fb.current.iter().all(|&p| p == 0xFF0000), "frame 0 red");
        // 50 ms later: throttled, still frame 0.
        run(&mut a, &mut fb, 0.05, false);
        assert!(fb.current.iter().all(|&p| p == 0xFF0000));
        // 100 ms: advances to frame 1.
        run(&mut a, &mut fb, 0.1, false);
        assert!(fb.current.iter().all(|&p| p == 0x00FF00), "frame 1 green");
        // 200 ms: wraps to frame 0.
        run(&mut a, &mut fb, 0.2, false);
        assert!(fb.current.iter().all(|&p| p == 0xFF0000));
    }

    #[test]
    fn missing_file_is_inert() {
        let mut a = Avi::from_config(&[1, 0, 0, 0], None);
        let mut fb = Framebuffer::new(4, 4);
        fb.fill(0x123456);
        run(&mut a, &mut fb, 0.0, false);
        assert!(fb.current.iter().all(|&px| px == 0x123456));
    }
}
