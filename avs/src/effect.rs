//! The effect abstraction and the nestable [`EffectList`] compositor — the AVS
//! preset is a tree of these, run top to bottom each frame.

use vis_api::VisData;

use crate::blend::{Blend, blend_buffer};
use crate::framebuffer::Framebuffer;

/// Per-frame inputs handed to every effect (the analog of AVS's
/// `render(visdata, isBeat, ...)` arguments, minus the buffers).
#[derive(Debug, Clone, Copy)]
pub struct Frame<'a> {
    /// Audio for this frame (spectrum + waveform, `[L, R]`, 576 points).
    pub data: &'a VisData,
    /// Whether a beat was detected this frame.
    pub is_beat: bool,
    /// Monotonic frame counter since the preset loaded.
    pub frame: u64,
    /// Seconds since the preset loaded (drives the EEL `t` time variable etc.).
    pub time: f64,
}

/// What an effect did to the framebuffer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RenderOut {
    /// Wrote into `fb.current` directly.
    NoSwap,
    /// Wrote into `fb.fbout`; the pipeline must swap it to `current`.
    Swap,
}

/// A single AVS effect (one entry in a preset's component list).
pub trait Effect: Send {
    /// Stable name for debugging / the (future) editor.
    fn name(&self) -> &str;

    /// Render one frame. Write into `fb.current` and return [`RenderOut::NoSwap`],
    /// or write into `fb.fbout` and return [`RenderOut::Swap`].
    fn render(&mut self, f: &Frame, fb: &mut Framebuffer) -> RenderOut;

    /// The original's `SET_BEAT`/`CLR_BEAT` render-return flags: after this
    /// effect renders, `Some(b)` rewrites `is_beat` for the effects that follow
    /// it **in the same list** (Custom BPM is the only setter). Like `isBeat`
    /// in `r_list.cpp` the change flows into nested lists rendered later, but
    /// never escapes back out of a list.
    fn beat_override(&self) -> Option<bool> {
        None
    }
}

/// A list of effects with a compositing blend mode — the AVS "Effect List"
/// component (the preset root is one of these). Lists nest arbitrarily.
pub struct EffectList {
    pub effects: Vec<Box<dyn Effect>>,
    /// How this list's output blends onto the incoming image (when nested).
    pub blend: Blend,
    /// Clear the framebuffer to black before running the children.
    pub clear_every_frame: bool,
    /// Whether the list is enabled at all.
    pub enabled: bool,
    name: String,
}

impl std::fmt::Debug for EffectList {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("EffectList")
            .field("effects", &self.effects.len())
            .field("blend", &self.blend)
            .field("clear_every_frame", &self.clear_every_frame)
            .finish()
    }
}

impl Default for EffectList {
    fn default() -> Self {
        Self {
            effects: Vec::new(),
            blend: Blend::Replace,
            clear_every_frame: false,
            enabled: true,
            name: "Effect List".into(),
        }
    }
}

impl EffectList {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn push(&mut self, e: Box<dyn Effect>) {
        self.effects.push(e);
    }

    /// Run every child over `fb.current` in order, swapping in transforms' output.
    fn run_children(&mut self, f: &Frame, fb: &mut Framebuffer) {
        if self.clear_every_frame {
            fb.fill(0);
        }
        // Local copy: Custom BPM's beat overrides affect only later siblings.
        let mut f = *f;
        for e in &mut self.effects {
            if e.render(&f, fb) == RenderOut::Swap {
                fb.swap();
            }
            if let Some(b) = e.beat_override() {
                f.is_beat = b;
            }
        }
    }
}

impl Effect for EffectList {
    fn name(&self) -> &str {
        &self.name
    }

    fn render(&mut self, f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        if !self.enabled {
            return RenderOut::NoSwap;
        }
        if self.blend == Blend::Replace {
            // Cheapest path: children render straight onto the live image.
            self.run_children(f, fb);
            return RenderOut::NoSwap;
        }
        // Nested non-replace list: snapshot the incoming image, let the children
        // build their result over a copy, then blend that back over the original.
        let incoming = fb.current.clone();
        self.run_children(f, fb);
        let mut result = fb.current.clone();
        fb.current.copy_from_slice(&incoming);
        blend_buffer(self.blend, &mut fb.current, &result);
        // (result kept distinct from fbout so transforms inside stay valid.)
        result.clear();
        RenderOut::NoSwap
    }
}
