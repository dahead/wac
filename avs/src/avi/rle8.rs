//! BI_RLE8 — Microsoft 8-bit run-length DIB compression (per the Windows SDK
//! description mirrored on multimedia.cx). Coordinates run bottom-up like any
//! DIB; end-of-line, end-of-bitmap and delta escapes let frames skip pixels,
//! so decoding runs over the previous frame's image (frame differencing).

/// Decode one RLE8 frame over `out` (top-down `0x00RRGGBB`).
pub(super) fn decode(d: &[u8], w: usize, h: usize, pal: &[u32; 256], out: &mut [u32]) {
    let (mut x, mut y) = (0usize, 0usize); // y is the bottom-up row
    let mut p = 0usize;
    while p + 1 < d.len() && y < h {
        let (count, val) = (d[p] as usize, d[p + 1]);
        p += 2;
        if count > 0 {
            // Encoded run: `count` pixels of palette index `val`.
            let row = (h - 1 - y) * w;
            for _ in 0..count {
                if x >= w {
                    break;
                }
                out[row + x] = pal[val as usize];
                x += 1;
            }
        } else {
            match val {
                0 => {
                    // End of line.
                    x = 0;
                    y += 1;
                }
                1 => return, // end of bitmap
                2 => {
                    // Delta: move right/up by the next two bytes.
                    if p + 1 >= d.len() {
                        return;
                    }
                    x = (x + d[p] as usize).min(w);
                    y += d[p + 1] as usize;
                    p += 2;
                }
                n => {
                    // Absolute run: `n` literal palette indices, word-aligned.
                    let n = n as usize;
                    if p + n > d.len() {
                        return;
                    }
                    let row = (h - 1 - y) * w;
                    for i in 0..n {
                        if x >= w {
                            break;
                        }
                        out[row + x] = pal[d[p + i] as usize];
                        x += 1;
                    }
                    p += n + (n & 1);
                }
            }
        }
    }
}
