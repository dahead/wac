//! Buffer Save (`r_stack`, id 18): copy/blend the frame into one of the 8
//! global buffers, or a saved buffer back over the frame. Real-world presets
//! chain these for multi-pass feedback (save early, distort, restore blended).

use crate::blend::{Blend, blend_buffer};
use crate::effect::{Effect, Frame, RenderOut};
use crate::framebuffer::{Framebuffer, NUM_GLOBAL_BUFFERS};

/// What Buffer Save does each frame — the config `dir` int.
const DIR_SAVE: i32 = 0;
const DIR_RESTORE: i32 = 1;
// 2 = alternate starting with save, 3 = alternate starting with restore.

#[derive(Debug)]
pub struct BufferSave {
    /// Save / restore / alternate (see the `DIR_*` values).
    pub dir: i32,
    /// Which global buffer (0-based).
    pub which: usize,
    /// How the source is combined onto the destination (0 = replace, 1 = 50/50,
    /// 2 = additive, 3 = every-other-pixel, 4 = sub1, 5 = every-other-line,
    /// 6 = xor, 7 = maximum, 8 = minimum, 9 = sub2, 10 = multiply,
    /// 11 = adjustable).
    pub blend: i32,
    /// Alpha for blend 11.
    pub adjblend_val: u8,
    /// Alternate-mode flip-flop (the original's `dir_ch`).
    dir_ch: bool,
}

impl Default for BufferSave {
    fn default() -> Self {
        Self {
            dir: DIR_SAVE,
            which: 0,
            blend: 0,
            adjblend_val: 128,
            dir_ch: false,
        }
    }
}

impl BufferSave {
    pub fn from_config(cfg: &[u8]) -> Self {
        let mut out = Self::default();
        let mut ints = super::cfg_ints(cfg);
        if let Some(v) = ints.next() {
            out.dir = v;
        }
        if let Some(v) = ints.next() {
            out.which = v.clamp(0, NUM_GLOBAL_BUFFERS as i32 - 1) as usize;
        }
        if let Some(v) = ints.next() {
            out.blend = v;
        }
        if let Some(v) = ints.next() {
            out.adjblend_val = v.clamp(0, 255) as u8;
        }
        out
    }
}

/// Combine `src` onto `dst` with a Buffer Save blend mode.
fn combine(blend: i32, adj: u8, dst: &mut [u32], src: &[u32], w: usize) {
    let mode = match blend {
        1 => Blend::FiftyFifty,
        2 => Blend::Additive,
        4 => Blend::Sub1,
        6 => Blend::Xor,
        7 => Blend::Maximum,
        8 => Blend::Minimum,
        9 => Blend::Sub2,
        10 => Blend::Multiply,
        11 => Blend::Adjustable(adj),
        3 => {
            // Every-other-pixel, chequered by row parity.
            let mut r = 0usize;
            for (dr, sr) in dst.chunks_mut(w).zip(src.chunks(w)) {
                let start = r;
                r ^= 1;
                for i in (start..w).step_by(2) {
                    dr[i] = sr[i];
                }
            }
            return;
        }
        5 => {
            // Every other line (rows 0, 2, 4, …).
            for (dr, sr) in dst.chunks_mut(w).zip(src.chunks(w)).step_by(2) {
                dr.copy_from_slice(sr);
            }
            return;
        }
        _ => Blend::Replace, // 0 and anything unknown
    };
    blend_buffer(mode, dst, src);
}

impl Effect for BufferSave {
    fn name(&self) -> &str {
        "Buffer Save"
    }

    fn render(&mut self, _f: &Frame, fb: &mut Framebuffer) -> RenderOut {
        let (w, h) = (fb.w, fb.h);
        // Restore-only never allocates: restoring a never-saved buffer is a no-op.
        let do_alloc = self.dir != DIR_RESTORE;
        let t_dir = if self.dir < 2 {
            self.dir
        } else {
            (self.dir & 1) ^ (self.dir_ch as i32)
        };
        self.dir_ch = !self.dir_ch;
        let Some(buf) = fb.globals.get(w, h, self.which, do_alloc) else {
            return RenderOut::NoSwap;
        };
        if t_dir == DIR_SAVE {
            combine(self.blend, self.adjblend_val, buf, &fb.current, w);
        } else {
            combine(self.blend, self.adjblend_val, &mut fb.current, buf, w);
        }
        RenderOut::NoSwap
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use vis_api::VisData;

    fn cfg(ints: &[i32]) -> Vec<u8> {
        ints.iter().flat_map(|i| i.to_le_bytes()).collect()
    }

    fn run(e: &mut BufferSave, fb: &mut Framebuffer) {
        let data = VisData::default();
        let f = Frame {
            data: &data,
            is_beat: false,
            frame: 0,
            time: 0.0,
        };
        e.render(&f, fb);
    }

    #[test]
    fn save_then_restore_round_trips() {
        let mut fb = Framebuffer::new(4, 4);
        fb.fill(0x0012_3456);
        run(&mut BufferSave::from_config(&cfg(&[0, 2, 0, 0])), &mut fb);
        fb.fill(0);
        run(&mut BufferSave::from_config(&cfg(&[1, 2, 0, 0])), &mut fb);
        assert!(fb.current.iter().all(|&p| p == 0x0012_3456));
    }

    #[test]
    fn restore_before_any_save_is_a_noop() {
        let mut fb = Framebuffer::new(4, 4);
        fb.fill(0x00AB_CDEF);
        run(&mut BufferSave::from_config(&cfg(&[1, 5, 0, 0])), &mut fb);
        assert!(fb.current.iter().all(|&p| p == 0x00AB_CDEF));
    }

    #[test]
    fn resize_invalidates_a_saved_buffer() {
        let mut fb = Framebuffer::new(4, 4);
        fb.fill(0x0011_1111);
        run(&mut BufferSave::from_config(&cfg(&[0, 0, 0, 0])), &mut fb);
        fb.resize(8, 8);
        fb.fill(0x0022_2222);
        run(&mut BufferSave::from_config(&cfg(&[1, 0, 0, 0])), &mut fb);
        // Stale 4×4 save discarded; restore was a no-op.
        assert!(fb.current.iter().all(|&p| p == 0x0022_2222));
    }

    #[test]
    fn alternate_mode_flips_between_save_and_restore() {
        let mut fb = Framebuffer::new(2, 2);
        let mut e = BufferSave::from_config(&cfg(&[2, 1, 0, 0]));
        fb.fill(0x0000_00AA);
        run(&mut e, &mut fb); // save AA
        fb.fill(0x0000_00BB);
        run(&mut e, &mut fb); // restore AA over BB
        assert!(fb.current.iter().all(|&p| p == 0x0000_00AA));
    }

    #[test]
    fn chequer_and_line_blends_copy_half() {
        let mut fb = Framebuffer::new(4, 4);
        fb.fill(0x0000_00FF);
        run(&mut BufferSave::from_config(&cfg(&[0, 3, 0, 0])), &mut fb);
        fb.fill(0);
        // Every-other-pixel restore: alternating columns per row.
        run(&mut BufferSave::from_config(&cfg(&[1, 3, 3, 0])), &mut fb);
        let lit = fb.current.iter().filter(|&&p| p == 0x0000_00FF).count();
        assert_eq!(lit, 8);

        let mut fb = Framebuffer::new(4, 4);
        fb.fill(0x0000_0011);
        run(&mut BufferSave::from_config(&cfg(&[0, 4, 0, 0])), &mut fb);
        fb.fill(0);
        // Every-other-line restore: rows 0 and 2.
        run(&mut BufferSave::from_config(&cfg(&[1, 4, 5, 0])), &mut fb);
        for y in 0..4 {
            let want = if y % 2 == 0 { 0x0000_0011 } else { 0 };
            assert!((0..4).all(|x| fb.current[y * 4 + x] == want), "row {y}");
        }
    }
}
