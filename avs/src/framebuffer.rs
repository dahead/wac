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
    /// Current line/point blend mode for draw effects (AVS's global
    /// `g_line_blend_mode`, set by the Set Render Mode effect). Like the
    /// original global it persists — nothing resets it per frame; a preset's
    /// Set Render Mode component re-asserts it every frame it renders. The
    /// startup default is Replace (the original's zero-initialised global).
    pub blend_mode: crate::blend::Blend,
    /// Line width for draw effects — the width byte of the same global
    /// (`(g_line_blend_mode >> 16) & 0xff`), also set by Set Render Mode.
    pub line_width: u8,
    /// The 8 global image buffers (AVS's `getGlobalBuffer` pool), used by
    /// Buffer Save for cross-effect / cross-frame feedback. Persist like the
    /// original globals — across frames and preset switches.
    pub globals: GlobalBuffers,
}

/// AVS's `NBUF` — the number of global buffers.
pub const NUM_GLOBAL_BUFFERS: usize = 8;

/// The `getGlobalBuffer` pool: each slot is allocated (zeroed) on first use at
/// the requested size, and thrown away when the size no longer matches.
#[derive(Debug, Default)]
pub struct GlobalBuffers {
    bufs: [Option<(usize, usize, Vec<u32>)>; NUM_GLOBAL_BUFFERS],
}

impl GlobalBuffers {
    /// `getGlobalBuffer(w, h, n, do_alloc)`: the buffer for slot `n` at `w`×`h`.
    /// A slot whose stored size differs is discarded; when absent it is only
    /// (re)created — zeroed — if `do_alloc` is set, else `None` (a restore
    /// before any save is a no-op).
    pub fn get(&mut self, w: usize, h: usize, n: usize, do_alloc: bool) -> Option<&mut [u32]> {
        let slot = self.bufs.get_mut(n)?;
        if let Some((bw, bh, _)) = slot
            && (*bw != w || *bh != h)
        {
            *slot = None;
        }
        if slot.is_none() {
            if !do_alloc {
                return None;
            }
            *slot = Some((w, h, vec![0; w * h]));
        }
        slot.as_mut().map(|(_, _, b)| b.as_mut_slice())
    }
}

impl Framebuffer {
    pub fn new(w: usize, h: usize) -> Self {
        let n = w.max(1) * h.max(1);
        Self {
            w: w.max(1),
            h: h.max(1),
            current: vec![0; n],
            fbout: vec![0; n],
            blend_mode: crate::blend::Blend::Replace,
            line_width: 1,
            globals: GlobalBuffers::default(),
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
