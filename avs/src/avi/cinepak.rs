//! Cinepak ("cvid") — a strip-based vector quantizer with V1 (one vector per
//! 4×4 block) and V4 (four vectors) codebooks, per Tim Ferguson's format
//! description. Codebooks persist across frames (inter frames update entries
//! selectively); u/v are two's-complement signed and convert to RGB as
//! `r = y + 2v`, `g = y − u/2 − v`, `b = y + 2u`.
//!
//! All multi-byte values are big-endian.

/// One codebook entry: 4 luma values + signed u/v (u = v = 0 in 8-bpp mode,
/// which is greyscale).
#[derive(Clone, Copy, Default)]
struct Entry {
    y: [u8; 4],
    u: i16,
    v: i16,
}

impl Entry {
    fn rgb(&self, i: usize) -> u32 {
        let y = self.y[i] as i32;
        let clamp = |v: i32| v.clamp(0, 255) as u32;
        clamp(y + 2 * self.v as i32) << 16
            | clamp(y - self.u as i32 / 2 - self.v as i32) << 8
            | clamp(y + 2 * self.u as i32)
    }
}

#[derive(Clone)]
struct Strip {
    v1: [Entry; 256],
    v4: [Entry; 256],
}

impl Default for Strip {
    fn default() -> Self {
        Self {
            v1: [Entry::default(); 256],
            v4: [Entry::default(); 256],
        }
    }
}

fn u16be(d: &[u8], o: usize) -> usize {
    (d[o] as usize) << 8 | d[o + 1] as usize
}

fn u32be(d: &[u8], o: usize) -> u32 {
    (u16be(d, o) as u32) << 16 | u16be(d, o + 2) as u32
}

/// Decoder state: per-strip-index codebooks persisting across frames.
#[derive(Default)]
pub(super) struct Cinepak {
    strips: Vec<Strip>,
}

impl Cinepak {
    /// Decode one frame chunk over `out` (top-down `0x00RRGGBB`).
    pub(super) fn decode(&mut self, d: &[u8], w: usize, h: usize, out: &mut [u32]) {
        if d.len() < 10 {
            return;
        }
        let flags = d[0];
        let n_strips = u16be(d, 8);
        self.strips
            .resize(n_strips.max(self.strips.len()), Strip::default());

        let mut pos = 10usize;
        let mut prev_y2 = 0usize;
        for i in 0..n_strips {
            if pos + 12 > d.len() {
                return;
            }
            let strip_id = u16be(d, pos);
            let strip_size = u16be(d, pos + 2);
            let mut y1 = u16be(d, pos + 4);
            let x1 = u16be(d, pos + 6);
            let mut y2 = u16be(d, pos + 8);
            let x2 = u16be(d, pos + 10);
            // Common quirk: strips after the first often encode y1=0 with y2
            // holding the strip height, meaning "continue below the previous
            // strip".
            if y1 == 0 && i > 0 {
                y1 = prev_y2;
                y2 += prev_y2;
            }
            prev_y2 = y2;
            let strip_end = (pos + strip_size).min(d.len());
            pos += 12;

            // Frame-flags bit 0 clear: strips after the first start from the
            // previous strip's codebooks (set: each keeps its own from the
            // previous frame).
            if i > 0 && flags & 1 == 0 {
                self.strips[i] = self.strips[i - 1].clone();
            }
            let intra = strip_id == 0x1000;

            while pos + 4 <= strip_end {
                let id = u16be(d, pos);
                let size = u16be(d, pos + 2).max(4);
                let body = &d[pos + 4..(pos + size).min(strip_end)];
                let strip = &mut self.strips[i];
                match id {
                    0x2000 | 0x2200 => read_codebook(body, true, id == 0x2000, strip),
                    0x2400 | 0x2600 => read_codebook(body, false, id == 0x2400, strip),
                    0x2100 | 0x2300 => update_codebook(body, true, id == 0x2100, strip),
                    0x2500 | 0x2700 => update_codebook(body, false, id == 0x2500, strip),
                    0x3000 | 0x3100 | 0x3200 => {
                        paint(body, id, strip, (x1, y1, x2, y2), w, h, intra, out);
                    }
                    _ => {}
                }
                pos += size;
            }
            pos = strip_end;
        }
    }
}

fn read_entry(d: &[u8], o: usize, color: bool) -> Entry {
    Entry {
        y: [d[o], d[o + 1], d[o + 2], d[o + 3]],
        u: if color { d[o + 4] as i8 as i16 } else { 0 },
        v: if color { d[o + 5] as i8 as i16 } else { 0 },
    }
}

/// Intra codebook list: entries from index 0.
fn read_codebook(d: &[u8], color: bool, is_v4: bool, strip: &mut Strip) {
    let step = if color { 6 } else { 4 };
    let book = if is_v4 { &mut strip.v4 } else { &mut strip.v1 };
    for (n, e) in book.iter_mut().enumerate() {
        let o = n * step;
        if o + step > d.len() {
            break;
        }
        *e = read_entry(d, o, color);
    }
}

/// Inter codebook update: 32-bit flag words select which entries refresh.
fn update_codebook(d: &[u8], color: bool, is_v4: bool, strip: &mut Strip) {
    let step = if color { 6 } else { 4 };
    let book = if is_v4 { &mut strip.v4 } else { &mut strip.v1 };
    let mut pos = 0usize;
    let mut n = 0usize;
    while pos + 4 <= d.len() && n < 256 {
        let flags = u32be(d, pos);
        pos += 4;
        for bit in (0..32).rev() {
            if n >= 256 {
                break;
            }
            if flags >> bit & 1 == 1 {
                if pos + step > d.len() {
                    return;
                }
                book[n] = read_entry(d, pos, color);
                pos += step;
            }
            n += 1;
        }
    }
}

/// Paint the strip's blocks from a 0x30xx vector chunk.
#[allow(clippy::too_many_arguments)]
fn paint(
    d: &[u8],
    id: usize,
    strip: &Strip,
    rect: (usize, usize, usize, usize),
    w: usize,
    h: usize,
    _intra: bool,
    out: &mut [u32],
) {
    let (x1, y1, x2, y2) = rect;
    let mut pos = 0usize;
    let mut flags = 0u32;
    let mut bits = 0u32;
    let next_bit = |pos: &mut usize, flags: &mut u32, bits: &mut u32| -> Option<bool> {
        if *bits == 0 {
            if *pos + 4 > d.len() {
                return None;
            }
            *flags = u32be(d, *pos);
            *pos += 4;
            *bits = 32;
        }
        *bits -= 1;
        Some(*flags >> *bits & 1 == 1)
    };

    let mut by = y1;
    while by < y2.min(h) {
        let mut bx = x1;
        while bx < x2.min(w) {
            enum Code {
                Skip,
                V1,
                V4,
            }
            let code = match id {
                0x3200 => Code::V1,
                0x3000 => match next_bit(&mut pos, &mut flags, &mut bits) {
                    Some(true) => Code::V4,
                    Some(false) => Code::V1,
                    None => return,
                },
                _ => match next_bit(&mut pos, &mut flags, &mut bits) {
                    Some(false) => Code::Skip,
                    Some(true) => match next_bit(&mut pos, &mut flags, &mut bits) {
                        Some(true) => Code::V4,
                        Some(false) => Code::V1,
                        None => return,
                    },
                    None => return,
                },
            };
            match code {
                Code::Skip => {}
                Code::V1 => {
                    if pos >= d.len() {
                        return;
                    }
                    let e = &strip.v1[d[pos] as usize];
                    pos += 1;
                    // One vector covers the block: y0/y1/y2/y3 each fill a
                    // 2×2 quadrant.
                    for py in 0..4usize {
                        for px in 0..4usize {
                            put(out, w, h, bx + px, by + py, e.rgb((py / 2) * 2 + px / 2));
                        }
                    }
                }
                Code::V4 => {
                    if pos + 4 > d.len() {
                        return;
                    }
                    for (q, &r) in d[pos..pos + 4].iter().enumerate() {
                        let e = &strip.v4[r as usize];
                        let (qx, qy) = (bx + (q % 2) * 2, by + (q / 2) * 2);
                        for py in 0..2usize {
                            for px in 0..2usize {
                                put(out, w, h, qx + px, qy + py, e.rgb(py * 2 + px));
                            }
                        }
                    }
                    pos += 4;
                }
            }
            bx += 4;
        }
        by += 4;
    }
}

fn put(out: &mut [u32], w: usize, h: usize, x: usize, y: usize, px: u32) {
    if x < w && y < h {
        out[y * w + x] = px;
    }
}
