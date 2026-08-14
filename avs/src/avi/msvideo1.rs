//! Microsoft Video 1 ("CRAM") — a 4×4-block vector quantizer with frame
//! differencing, in 8-bit palettized and 16-bit RGB555 variants (per the
//! multimedia.cx description). Blocks run bottom-to-top, left-to-right;
//! skipped blocks keep the previous frame's pixels.

use super::{rgb555, u16le};

/// Decode one frame over `out` (top-down `0x00RRGGBB`).
pub(super) fn decode(d: &[u8], w: usize, h: usize, bpp: u16, pal: &[u32; 256], out: &mut [u32]) {
    let (bw, bh) = (w / 4, h / 4);
    let total = bw * bh;
    let mut block = 0usize;
    let mut p = 0usize;

    // Write pixel (row `r`, col `c`) of the current block, both bottom-up.
    let put = |out: &mut [u32], block: usize, r: usize, c: usize, px: u32| {
        let bx = (block % bw) * 4;
        let by = (block / bw) * 4; // bottom-up pixel row of the block's base
        let yy = h - 1 - (by + r);
        out[yy * w + bx + c] = px;
    };

    while block < total {
        if p + 2 > d.len() {
            return;
        }
        let (a, b) = (d[p] as u32, d[p + 1] as u32);
        p += 2;
        if a == 0 && b == 0 {
            return; // end of stream
        }
        if (0x84..0x88).contains(&b) {
            // Skip blocks (frame differencing).
            block += ((b - 0x84) * 256 + a) as usize;
            continue;
        }
        let flags = a | b << 8; // bit r*4+c selects color_a for that pixel
        if bpp == 8 {
            if b < 0x80 {
                // 2-color: two palette indices follow.
                if p + 2 > d.len() {
                    return;
                }
                let ca = pal[d[p] as usize];
                let cb = pal[d[p + 1] as usize];
                p += 2;
                for i in 0..16 {
                    put(
                        out,
                        block,
                        i / 4,
                        i % 4,
                        if flags >> i & 1 == 1 { ca } else { cb },
                    );
                }
            } else if b >= 0x90 {
                // 8-color: two palette indices per 2×2 quad
                // (quad1 lower-left, quad2 lower-right, quad3/4 upper).
                if p + 8 > d.len() {
                    return;
                }
                for i in 0..16 {
                    let (r, c) = (i / 4, i % 4);
                    let quad = (r / 2) * 2 + c / 2;
                    let ca = pal[d[p + quad * 2] as usize];
                    let cb = pal[d[p + quad * 2 + 1] as usize];
                    put(out, block, r, c, if flags >> i & 1 == 1 { ca } else { cb });
                }
                p += 8;
            } else {
                // 1-color: byte_a fills the block.
                let px = pal[a as usize];
                for i in 0..16 {
                    put(out, block, i / 4, i % 4, px);
                }
            }
        } else if b < 0x80 {
            // 16-bit 2- or 8-color: the first color's high bit picks the mode.
            if p + 4 > d.len() {
                return;
            }
            let c0 = u16le(d, p);
            let c1 = u16le(d, p + 2);
            p += 4;
            if c0 & 0x8000 != 0 {
                // 8-color: c0/c1 are quad1; three more color pairs follow.
                if p + 12 > d.len() {
                    return;
                }
                let mut q = [[c0, c1], [0; 2], [0; 2], [0; 2]];
                for (i, pair) in q.iter_mut().enumerate().skip(1) {
                    *pair = [u16le(d, p + (i - 1) * 4), u16le(d, p + (i - 1) * 4 + 2)];
                }
                p += 12;
                for i in 0..16 {
                    let (r, c) = (i / 4, i % 4);
                    let quad = (r / 2) * 2 + c / 2;
                    let px = rgb555(q[quad][if flags >> i & 1 == 1 { 0 } else { 1 }]);
                    put(out, block, r, c, px);
                }
            } else {
                for i in 0..16 {
                    let px = rgb555(if flags >> i & 1 == 1 { c0 } else { c1 });
                    put(out, block, i / 4, i % 4, px);
                }
            }
        } else {
            // 16-bit 1-color: byte_a/byte_b are the RGB555 word itself.
            let px = rgb555(a | b << 8);
            for i in 0..16 {
                put(out, block, i / 4, i % 4, px);
            }
        }
        block += 1;
    }
}
