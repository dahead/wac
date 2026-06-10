//! The AVS render target: a CPU pixel buffer plus a scratch "fbout" buffer for
//! transform effects, mirroring the original's `int *framebuffer, int *fbout`.
//!
//! Pixels are `0x00RRGGBB` (8 bits each, blue in the low byte) — the layout
//! `softbuffer` presents directly, so no conversion at blit time. Effects that
//! transform the image render into [`Framebuffer::fbout`] and return
//! [`RenderOut::Swap`]; the pipeline then swaps the two buffers.

/// Pack 8-bit channels into a `0x00RRGGBB` pixel.
#[inline]
pub fn rgb(r: u8, g: u8, b: u8) -> u32 {
    (r as u32) << 16 | (g as u32) << 8 | b as u32
}

/// Unpack a `0x00RRGGBB` pixel into `(r, g, b)`.
#[inline]
pub fn unrgb(p: u32) -> (u8, u8, u8) {
    ((p >> 16) as u8, (p >> 8) as u8, p as u8)
}

/// Double-buffered CPU framebuffer.
#[derive(Debug)]
pub struct Framebuffer {
    pub w: usize,
    pub h: usize,
    /// The live image (what gets presented).
    pub current: Vec<u32>,
    /// Scratch buffer for transforms; contents undefined between effects.
    pub fbout: Vec<u32>,
    /// Current line/point blend mode for draw effects (AVS's global "render
    /// mode", set by the Set Render Mode effect). Reset to the default each frame
    /// by the engine; draw effects (e.g. Superscope) plot with it.
    pub blend_mode: crate::blend::Blend,
}

impl Framebuffer {
    pub fn new(w: usize, h: usize) -> Self {
        let n = w.max(1) * h.max(1);
        Self {
            w: w.max(1),
            h: h.max(1),
            current: vec![0; n],
            fbout: vec![0; n],
            blend_mode: crate::blend::Blend::Additive,
        }
    }

    /// Resize (and clear) both buffers if the dimensions changed.
    pub fn resize(&mut self, w: usize, h: usize) {
        let (w, h) = (w.max(1), h.max(1));
        if w == self.w && h == self.h {
            return;
        }
        self.w = w;
        self.h = h;
        self.current = vec![0; w * h];
        self.fbout = vec![0; w * h];
    }

    /// Swap the live image with the scratch buffer (after a transform).
    #[inline]
    pub fn swap(&mut self) {
        std::mem::swap(&mut self.current, &mut self.fbout);
    }

    /// Fill the live image with a single colour.
    pub fn fill(&mut self, color: u32) {
        self.current.fill(color);
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.current.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.current.is_empty()
    }
}
