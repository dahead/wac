//! Minimal AVI (RIFF) demuxer + the codecs AVS-era clips actually used, for
//! the **Render / AVI** effect: uncompressed DIB (8/16/24/32 bpp), RLE8,
//! Microsoft Video 1 (8/16 bpp) and Cinepak. Pure Rust — the original leaned
//! on Video for Windows (`AVIStreamGetFrame` + `DrawDibDraw`) for all of this.
//!
//! Sources: the multimedia.cx format descriptions (Microsoft Video 1,
//! Microsoft RLE) and Tim Ferguson's "Cinepak (CVID) stream format" (2001).
//!
//! Decoded frames come out top-down as `0x00RRGGBB`, the crate's framebuffer
//! format (the DIB bottom-up order is undone here, where the original flipped
//! rows while blitting). Delta codecs decode sequentially against the previous
//! frame; [`AviVideo::frame`] hides that by replaying from frame 0 when asked
//! to step backwards (the effect only ever wraps to 0).

mod cinepak;
mod msvideo1;
mod rle8;

use std::path::Path;

use cinepak::Cinepak;

pub(crate) fn u16le(d: &[u8], o: usize) -> u32 {
    d[o] as u32 | (d[o + 1] as u32) << 8
}

pub(crate) fn u32le(d: &[u8], o: usize) -> u32 {
    u16le(d, o) | u16le(d, o + 2) << 16
}

/// Expand 5-bit channels of an RGB555 word to 8 bits (with low-bit fill so
/// full-scale maps to 255, like GDI).
pub(crate) fn rgb555(c: u32) -> u32 {
    let e = |v: u32| (v << 3 | v >> 2) & 0xFF;
    e(c >> 10 & 31) << 16 | e(c >> 5 & 31) << 8 | e(c & 31)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Codec {
    Raw,
    Rle8,
    MsVideo1,
    Cinepak,
}

/// A demuxed AVI's video stream plus sequential-decode state.
pub struct AviVideo {
    pub w: usize,
    pub h: usize,
    codec: Codec,
    bit_count: u16,
    /// Negative `biHeight`: uncompressed rows are stored top-down (no flip).
    top_down: bool,
    palette: [u32; 256],
    /// (offset, len) of each video frame chunk in `data`, stream order.
    frames: Vec<(usize, usize)>,
    data: Vec<u8>,
    /// Last decoded frame, top-down `0x00RRGGBB`.
    prev: Vec<u32>,
    /// Index of the next frame `decode_step` will consume.
    next: usize,
    cinepak: Cinepak,
}

impl std::fmt::Debug for AviVideo {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AviVideo")
            .field("w", &self.w)
            .field("h", &self.h)
            .field("codec", &self.codec)
            .field("frames", &self.frames.len())
            .finish_non_exhaustive()
    }
}

impl AviVideo {
    /// Open and demux; `None` on any structural problem or unsupported codec
    /// (the original's effect silently disables itself the same way).
    pub fn open(path: &Path) -> Option<Self> {
        let data = std::fs::read(path).ok()?;
        Self::parse(data)
    }

    pub fn parse(data: Vec<u8>) -> Option<Self> {
        if data.len() < 12 || &data[0..4] != b"RIFF" || &data[8..12] != b"AVI " {
            return None;
        }

        // Walk the top-level chunks: LIST hdrl (stream headers), LIST movi
        // (frame data). Streams are numbered in `strl` order; we take the
        // first `vids` stream and collect its `##db`/`##dc` chunks.
        let mut video_stream: Option<usize> = None;
        let mut stream_no = 0usize;
        let mut bit_count = 0u16;
        let mut top_down = false;
        let mut compression = 0u32;
        let mut palette = [0u32; 256];
        let (mut w, mut h) = (0usize, 0usize);
        let mut frames = Vec::new();

        let mut walk = |id: &[u8], body_off: usize, body: &[u8]| {
            if id == b"strh" {
                if &body[0..4] == b"vids" && video_stream.is_none() {
                    video_stream = Some(stream_no);
                }
                stream_no += 1;
            } else if id == b"strf"
                && stream_no > 0
                && video_stream == Some(stream_no - 1)
                && w == 0
                && body.len() >= 40
            {
                // BITMAPINFOHEADER (+ palette for <=8 bpp).
                w = (u32le(body, 4) as i32).unsigned_abs() as usize;
                let bi_h = u32le(body, 8) as i32;
                h = bi_h.unsigned_abs() as usize;
                top_down = bi_h < 0;
                bit_count = u16le(body, 14) as u16;
                compression = u32le(body, 16);
                if bit_count <= 8 {
                    let n = match u32le(body, 32) as usize {
                        0 => 1usize << bit_count,
                        n => n,
                    }
                    .min(256);
                    for (i, p) in palette.iter_mut().enumerate().take(n) {
                        let o = 40 + i * 4; // RGBQUAD is B,G,R,0 — LE read = 0x00RRGGBB
                        if o + 4 <= body.len() {
                            *p = u32le(body, o) & 0xFF_FFFF;
                        }
                    }
                }
            } else if id[2..4].eq_ignore_ascii_case(b"db") || id[2..4].eq_ignore_ascii_case(b"dc") {
                let stream = (id[0] as char)
                    .to_digit(10)
                    .zip((id[1] as char).to_digit(10))
                    .map(|(a, b)| a * 10 + b);
                if stream.map(|s| s as usize) == video_stream {
                    frames.push((body_off, body.len()));
                }
            }
            Some(())
        };
        scan_chunks(&data, 12, data.len(), &mut walk)?;

        let codec = match (compression, bit_count) {
            (0, 8 | 16 | 24 | 32) => Codec::Raw,
            (1, 8) => Codec::Rle8,
            (c, 8 | 16)
                if [*b"CRAM", *b"MSVC", *b"WHAM"].contains(&c.to_le_bytes())
                    || [*b"cram", *b"msvc", *b"wham"].contains(&c.to_le_bytes()) =>
            {
                Codec::MsVideo1
            }
            (c, _) if c.to_le_bytes() == *b"cvid" || c.to_le_bytes() == *b"CVID" => Codec::Cinepak,
            _ => return None,
        };
        if w == 0 || h == 0 || frames.is_empty() {
            return None;
        }
        Some(Self {
            w,
            h,
            codec,
            bit_count,
            top_down,
            palette,
            frames,
            data,
            prev: vec![0; w * h],
            next: 0,
            cinepak: Cinepak::default(),
        })
    }

    /// Number of frames (the original's `AVIStreamLength`).
    pub fn len(&self) -> usize {
        self.frames.len()
    }

    pub fn is_empty(&self) -> bool {
        self.frames.is_empty()
    }

    /// Decode frame `i` (top-down `0x00RRGGBB`, `w`×`h`). Sequential access is
    /// cheap; stepping backwards replays from 0 (delta codecs need history).
    pub fn frame(&mut self, i: usize) -> &[u32] {
        let i = i % self.frames.len();
        if i + 1 == self.next {
            return &self.prev; // repeat of the current frame
        }
        if i < self.next {
            self.prev.fill(0);
            self.next = 0;
            self.cinepak = Cinepak::default();
        }
        while self.next <= i {
            let (off, len) = self.frames[self.next];
            // Zero-length chunks are dropped frames: keep the previous image.
            if len > 0 {
                let chunk = &self.data[off..off + len];
                let (w, h) = (self.w, self.h);
                match self.codec {
                    Codec::Raw => decode_raw(
                        chunk,
                        w,
                        h,
                        self.bit_count,
                        self.top_down,
                        &self.palette,
                        &mut self.prev,
                    ),
                    Codec::Rle8 => rle8::decode(chunk, w, h, &self.palette, &mut self.prev),
                    Codec::MsVideo1 => {
                        msvideo1::decode(chunk, w, h, self.bit_count, &self.palette, &mut self.prev)
                    }
                    Codec::Cinepak => self.cinepak.decode(chunk, w, h, &mut self.prev),
                }
            }
            self.next += 1;
        }
        &self.prev
    }
}

/// Walk RIFF sub-chunks in `data[start..end)`, recursing into `LIST`s, and
/// hand each leaf chunk (id, absolute body offset, body) to `f`.
fn scan_chunks(
    data: &[u8],
    mut pos: usize,
    end: usize,
    f: &mut impl FnMut(&[u8], usize, &[u8]) -> Option<()>,
) -> Option<()> {
    while pos + 8 <= end {
        let id = &data[pos..pos + 4];
        let size = u32le(data, pos + 4) as usize;
        let body = pos + 8;
        if body + size > data.len() {
            return Some(()); // truncated file: keep what we have
        }
        if id == b"LIST" || id == b"RIFF" {
            scan_chunks(data, body + 4, body + size, f)?;
        } else {
            f(id, body, &data[body..body + size])?;
        }
        pos = body + size + (size & 1); // chunks pad to even offsets
    }
    Some(())
}

/// Uncompressed DIB: bottom-up rows (top-down when `biHeight` was negative),
/// stride padded to 4 bytes.
fn decode_raw(
    d: &[u8],
    w: usize,
    h: usize,
    bpp: u16,
    top_down: bool,
    pal: &[u32; 256],
    out: &mut [u32],
) {
    let stride = (w * bpp as usize / 8).div_ceil(4) * 4;
    for y in 0..h {
        if d.len() < y * stride + w * bpp as usize / 8 {
            return; // truncated frame
        }
        let row = &d[y * stride..];
        let dy = if top_down { y } else { h - 1 - y };
        let dst = &mut out[dy * w..][..w];
        match bpp {
            8 => {
                for (x, d) in dst.iter_mut().enumerate() {
                    *d = pal[row[x] as usize];
                }
            }
            16 => {
                for (x, d) in dst.iter_mut().enumerate() {
                    *d = rgb555(u16le(row, x * 2));
                }
            }
            24 => {
                for (x, d) in dst.iter_mut().enumerate() {
                    let o = x * 3;
                    *d = (row[o + 2] as u32) << 16 | (row[o + 1] as u32) << 8 | row[o] as u32;
                }
            }
            _ => {
                for (x, d) in dst.iter_mut().enumerate() {
                    *d = u32le(row, x * 4) & 0xFF_FFFF;
                }
            }
        }
    }
}
