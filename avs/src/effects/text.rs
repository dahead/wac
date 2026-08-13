//! **Text** (`r_text`): renders a `;`-separated word list, one word at a time,
//! cycling on a frame timer or on beats, with alignment + percent shifts,
//! outline/shadow, additive/50-50 blending, and random word/position modes.
//!
//! The original draws through GDI (`CreateFontIndirect`/`DrawText`); we can't
//! reproduce Windows fonts, so glyphs come from the embedded 8×8 bitmap font
//! ([`crate::font`]) scaled to the `LOGFONT` height. All the *behavior* —
//! timers, word selection, placement, blend gating — is ported from the
//! original; only the letterforms are approximated.

use crate::blend::{Blend, blend_pixel};
use crate::effect::{Effect, Frame, RenderOut};
use crate::font;
use crate::framebuffer::Framebuffer;

/// `DT_CENTER` / `DT_RIGHT` (`DT_LEFT` is 0) — the config stores DT_* values.
const DT_CENTER: i32 = 1;
const DT_RIGHT: i32 = 2;
/// `DT_VCENTER` / `DT_BOTTOM` (`DT_TOP` is 0).
const DT_VCENTER: i32 = 4;
const DT_BOTTOM: i32 = 8;

/// Marks untouched pixels in the compose buffer (alpha byte set — never a
/// valid `0x00RRGGBB` pixel), so each text pixel blends exactly once, like the
/// original's clip-color key.
const EMPTY: u32 = 0xFF00_0000;

pub(crate) struct Rng(u32);
impl Rng {
    fn next(&mut self) -> u32 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 17;
        x ^= x << 5;
        self.0 = x;
        x
    }
}

/// Text (`r_text`). Config fields are `pub(crate)` for the preset loader.
pub struct Text {
    pub(crate) enabled: bool,
    /// Text colour, already in framebuffer order (the original stores it
    /// swapped and un-swaps only for GDI).
    pub(crate) color: u32,
    /// Additive blend.
    pub(crate) blend: bool,
    /// 50/50 blend (additive wins if both are set).
    pub(crate) blendavg: bool,
    /// Beat-driven mode: show the word for `onbeat_speed` frames per beat.
    pub(crate) onbeat: bool,
    /// Alternate a blank frame between words.
    pub(crate) insert_blank: bool,
    /// Re-randomise the position on every word change.
    pub(crate) random_pos: bool,
    /// `DT_TOP`/`DT_VCENTER`/`DT_BOTTOM`.
    pub(crate) valign: i32,
    /// `DT_LEFT`/`DT_CENTER`/`DT_RIGHT`.
    pub(crate) halign: i32,
    /// Frames a word stays up after a beat (onbeat mode).
    pub(crate) onbeat_speed: i32,
    /// Frames per word (timer mode).
    pub(crate) norm_speed: i32,
    /// The `;`-separated word list.
    pub(crate) text: String,
    pub(crate) outline: bool,
    pub(crate) outline_color: u32,
    /// Horizontal shift in percent of the width.
    pub(crate) xshift: i32,
    /// Vertical shift in percent of the height.
    pub(crate) yshift: i32,
    pub(crate) outline_size: i32,
    /// Pick words at random instead of cycling.
    pub(crate) random_word: bool,
    /// Drop shadow (outline wins if both are set).
    pub(crate) shadow: bool,
    /// Glyph scale, derived from the preset's `LOGFONT` height.
    pub(crate) scale: usize,

    pub(crate) curword: i32,
    pub(crate) nf: i32,
    pub(crate) nb: i32,
    pub(crate) oddeven: i32,
    pub(crate) cur_halign: i32,
    pub(crate) cur_valign: i32,
    pub(crate) cur_xshift: i32,
    pub(crate) cur_yshift: i32,
    pub(crate) rng: Rng,
    pub(crate) scratch: Vec<u32>,
}

impl std::fmt::Debug for Text {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Text").field("text", &self.text).finish()
    }
}

impl Default for Text {
    fn default() -> Self {
        // The original's constructor defaults.
        Self {
            enabled: true,
            color: 0xFF_FFFF,
            blend: false,
            blendavg: false,
            onbeat: false,
            insert_blank: false,
            random_pos: false,
            valign: DT_VCENTER,
            halign: DT_CENTER,
            onbeat_speed: 15,
            norm_speed: 15,
            text: String::new(),
            outline: false,
            outline_color: 0,
            xshift: 0,
            yshift: 0,
            outline_size: 1,
            random_word: false,
            shadow: false,
            scale: 2,
            curword: 0,
            nf: 0,
            nb: 0,
            oddeven: 0,
            cur_halign: DT_CENTER,
            cur_valign: DT_VCENTER,
            cur_xshift: 0,
            cur_yshift: 0,
            rng: Rng(0x8badf00d),
            scratch: Vec::new(),
        }
    }
}

impl Text {
    /// Snap the runtime alignment/shift state to the configured values
    /// (the original's `forcealign`/`shiftinit` on load).
    pub(crate) fn init_placement(mut self) -> Self {
        self.cur_halign = self.halign;
        self.cur_valign = self.valign;
        self.cur_xshift = self.xshift;
        self.cur_yshift = self.yshift;
        self
    }

    /// Number of `;` separators (`getNWords`) — one less than the word count.
    fn nwords(&self) -> i32 {
        self.text.bytes().filter(|&b| b == b';').count() as i32
    }

    /// The `n`th `;`-separated word, with the original's `$(playpos)` /
    /// `$(playlen)` tokens standing in as `0:00` (no player link here).
    fn word(&self, n: i32) -> String {
        let raw = self
            .text
            .split(';')
            .nth(n.max(0) as usize)
            .unwrap_or_default();
        let mut out = String::with_capacity(raw.len());
        let mut rest = raw;
        while let Some(i) = rest.find("$(") {
            let tail = &rest[i..];
            let token = tail.len() >= 9
                && (tail[..9].eq_ignore_ascii_case("$(playpos")
                    || tail[..9].eq_ignore_ascii_case("$(playlen"));
            if let Some(end) = tail.find(')')
                && token
            {
                out.push_str(&rest[..i]);
                out.push_str("0:00");
                rest = &tail[end + 1..];
            } else {
                out.push_str(&rest[..i + 2]);
                rest = &tail[2..];
            }
        }
        out.push_str(rest);
        out
    }

    /// Compose one word into `scratch` (fill + outline/shadow) at the current
    /// alignment, and return true if anything was drawn.
    fn compose(&mut self, word: &str, w: usize, h: usize) -> bool {
        self.scratch.resize(w * h, EMPTY);
        self.scratch.fill(EMPTY);
        if word.is_empty() {
            return false;
        }
        let tw = font::text_width(word, self.scale) as i32;
        let th = (font::GLYPH_H * self.scale) as i32;
        let left = (self.cur_xshift as f32 * w as f32 / 100.0) as i32;
        let top = (self.cur_yshift as f32 * h as f32 / 100.0) as i32;
        let x = match self.cur_halign {
            DT_CENTER => left + (w as i32 - tw) / 2,
            DT_RIGHT => left + w as i32 - tw,
            _ => left,
        };
        let y = match self.cur_valign {
            DT_VCENTER => top + (h as i32 - th) / 2,
            DT_BOTTOM => top + h as i32 - th,
            _ => top,
        };
        let put = |dx: i32, dy: i32, color: u32, s: &mut Vec<u32>| {
            font::draw_text(s, w, h, x + dx, y + dy, word, color, self.scale);
        };
        let os = self.outline_size;
        if self.outline {
            let mut s = std::mem::take(&mut self.scratch);
            for (dx, dy) in [
                (-os, -os),
                (0, -os),
                (os, -os),
                (-os, 0),
                (os, 0),
                (-os, os),
                (0, os),
                (os, os),
            ] {
                put(dx, dy, self.outline_color, &mut s);
            }
            self.scratch = s;
        } else if self.shadow {
            let mut s = std::mem::take(&mut self.scratch);
            put(os, os, self.outline_color, &mut s);
            self.scratch = s;
        }
        let mut s = std::mem::take(&mut self.scratch);
        put(0, 0, self.color, &mut s);
        self.scratch = s;
        true
    }
}

impl Effect for Text {
    fn name(&self) -> &str {
        "Text"
    }

    fn render(&mut self, f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        if !self.enabled {
            return RenderOut::NoSwap;
        }
        let (w, h) = (fb.w, fb.h);

        // Word-advance trigger: the frame timer expired, or a beat landed
        // while the last beat's display window was over.
        let trigger = (!self.onbeat && self.nf >= self.norm_speed)
            || (self.onbeat && f.is_beat && self.nb == 0);
        if trigger {
            if !(self.insert_blank && self.oddeven % 2 == 0) {
                let n = (self.nwords() + 1).max(1);
                self.curword = if self.random_word {
                    (self.rng.next() % n as u32) as i32
                } else {
                    (self.curword + 1) % n
                };
            }
            self.oddeven = (self.oddeven + 1) % 2;
        }
        if self.onbeat && f.is_beat && self.nb == 0 {
            self.nb = self.onbeat_speed;
        }

        let word = if self.insert_blank && self.oddeven == 0 {
            String::new()
        } else {
            self.word(self.curword)
        };

        // Same trigger, after `nb` was armed: reset the frame timer and pick
        // the position (random or configured).
        if (!self.onbeat && self.nf >= self.norm_speed)
            || (self.onbeat && f.is_beat && self.nb == self.onbeat_speed)
        {
            self.nf = 0;
            if self.random_pos && w > 0 && h > 0 {
                let tw = font::text_width(&word, self.scale);
                let th = font::GLYPH_H * self.scale;
                self.cur_halign = 0; // DT_LEFT
                self.cur_valign = 0; // DT_TOP
                if tw < w {
                    let range = ((w - tw) as f32 / w as f32 * 100.0) as u32;
                    self.cur_xshift = (self.rng.next() % range.max(1)) as i32;
                }
                if th < h {
                    let range = ((h - th) as f32 / h as f32 * 100.0) as u32;
                    self.cur_yshift = (self.rng.next() % range.max(1)) as i32;
                }
            } else {
                self.cur_halign = self.halign;
                self.cur_valign = self.valign;
                self.cur_xshift = self.xshift;
                self.cur_yshift = self.yshift;
            }
        }

        // In onbeat mode nothing is drawn once the display window runs out.
        let visible = !(self.onbeat && self.nb == 0);
        if visible && self.compose(&word, w, h) {
            let mode = if self.blend {
                Some(Blend::Additive)
            } else if self.blendavg {
                Some(Blend::FiftyFifty)
            } else {
                None
            };
            for (d, &s) in fb.current.iter_mut().zip(self.scratch.iter()) {
                if s == EMPTY {
                    continue;
                }
                *d = match mode {
                    Some(m) => blend_pixel(m, *d, s),
                    None => s,
                };
            }
        }

        if !self.onbeat {
            self.nf += 1;
        }
        if self.onbeat && self.nb > 0 {
            self.nb -= 1;
        }
        RenderOut::NoSwap
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vis_api::VisData;

    fn run(e: &mut Text, fb: &mut Framebuffer, beat: bool) {
        let data = VisData::default();
        let f = Frame {
            data: &data,
            is_beat: beat,
            frame: 0,
            time: 0.0,
        };
        e.render(&f, fb);
    }

    fn count_color(fb: &Framebuffer, c: u32) -> usize {
        fb.current.iter().filter(|&&p| p == c).count()
    }

    #[test]
    fn draws_centered_word_in_color() {
        let mut t = Text {
            text: "HI".into(),
            scale: 1,
            ..Text::default()
        }
        .init_placement();
        let mut fb = Framebuffer::new(64, 32);
        run(&mut t, &mut fb, false);
        assert!(count_color(&fb, 0xFF_FFFF) > 0);
        // Centered: nothing in the leftmost/topmost rows.
        for x in 0..20 {
            assert_eq!(fb.current[16 * 64 + x], 0, "pixel at x={x} should be empty");
        }
    }

    #[test]
    fn cycles_words_on_the_frame_timer() {
        let mut t = Text {
            text: "A;B".into(),
            norm_speed: 1,
            scale: 1,
            ..Text::default()
        }
        .init_placement();
        assert_eq!(t.word(t.curword), "A");
        let mut fb = Framebuffer::new(32, 16);
        run(&mut t, &mut fb, false); // warm-up: nf 0->1
        run(&mut t, &mut fb, false); // nf hits normSpeed -> advance
        assert_eq!(t.word(t.curword), "B");
        run(&mut t, &mut fb, false); // advances every frame now
        assert_eq!(t.word(t.curword), "A"); // wrapped
    }

    #[test]
    fn onbeat_mode_only_draws_after_a_beat() {
        let mut t = Text {
            text: "X".into(),
            onbeat: true,
            onbeat_speed: 2,
            scale: 1,
            ..Text::default()
        }
        .init_placement();
        let mut fb = Framebuffer::new(32, 16);
        run(&mut t, &mut fb, false);
        assert_eq!(count_color(&fb, 0xFF_FFFF), 0); // no beat yet
        run(&mut t, &mut fb, true);
        assert!(count_color(&fb, 0xFF_FFFF) > 0); // beat window open
        fb.fill(0);
        run(&mut t, &mut fb, false);
        run(&mut t, &mut fb, false);
        fb.fill(0);
        run(&mut t, &mut fb, false); // window expired
        assert_eq!(count_color(&fb, 0xFF_FFFF), 0);
    }

    #[test]
    fn outline_surrounds_fill() {
        let mut t = Text {
            text: "O".into(),
            outline: true,
            outline_color: 0x00_00FF,
            scale: 2,
            ..Text::default()
        }
        .init_placement();
        let mut fb = Framebuffer::new(64, 32);
        run(&mut t, &mut fb, false);
        assert!(count_color(&fb, 0xFF_FFFF) > 0, "fill missing");
        assert!(count_color(&fb, 0x00_00FF) > 0, "outline missing");
    }

    #[test]
    fn playpos_token_renders_as_zero_time() {
        let t = Text {
            text: "pos $(playpos) end".into(),
            ..Text::default()
        };
        assert_eq!(t.word(0), "pos 0:00 end");
    }
}
