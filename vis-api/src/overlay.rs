//! The on-screen preset-picker overlay shared by the vis plugins (AVS,
//! MilkDrop). Each plugin owns its own `0x00RRGGBB` CPU framebuffer; this
//! module dims the live frame and draws the scrolling preset list over it with
//! the [`font`](crate::font) glyphs.
//!
//! Plain Rust compiled into each plugin — **not** part of the plugin ABI, so
//! changes here don't require a [`VIS_ABI_VERSION`](crate::VIS_ABI_VERSION) bump.

use crate::font;

/// Scale each channel of a `0x00RRGGBB` pixel by `factor` in `0.0..=1.0`.
fn dim(p: u32, factor: f32) -> u32 {
    let r = ((p >> 16 & 0xff) as f32 * factor) as u32;
    let g = ((p >> 8 & 0xff) as f32 * factor) as u32;
    let b = ((p & 0xff) as f32 * factor) as u32;
    (r << 16) | (g << 8) | b
}

/// Fill an axis-aligned rectangle (clipped to the buffer) with `color`.
#[allow(clippy::too_many_arguments)]
fn fill_rect(buf: &mut [u32], w: usize, h: usize, x: i32, y: i32, rw: i32, rh: i32, color: u32) {
    for yy in y.max(0)..(y + rh).min(h as i32) {
        for xx in x.max(0)..(x + rw).min(w as i32) {
            buf[yy as usize * w + xx as usize] = color;
        }
    }
}

/// How long the plugins keep a preset-name toast on screen.
pub const TOAST_SECS: f32 = 2.5;

/// Draw a short-lived preset-name toast (bottom-left corner) over the live
/// frame: a dark backing bar with the name in the shared bitmap font. The
/// plugins show it for [`TOAST_SECS`] after a preset switch, so hotkey cycles
/// (`←`/`→`, `y`/`u`, `r`, Space) give visible feedback.
pub fn draw_toast(buf: &mut [u32], w: usize, h: usize, text: &str) {
    let scale = 2usize;
    let pad = 6i32;
    let margin = 14i32;
    let tw = font::text_width(text, scale) as i32;
    let th = (font::GLYPH_H * scale) as i32;
    let x0 = margin;
    let y0 = h as i32 - margin - th;
    fill_rect(
        buf,
        w,
        h,
        x0 - pad,
        y0 - pad,
        tw + 2 * pad,
        th + 2 * pad,
        0x0010_1820,
    );
    font::draw_text(buf, w, h, x0, y0, text, 0x00FF_FFFF, scale);
}

/// Draw the preset-picker overlay over the rendered frame: dim the background,
/// then list the preset names with the highlighted (`sel`) row and a marker on
/// the currently loaded (`current`) preset. `strip_ext` is the file extension
/// (with dot, e.g. `".avs"`) removed from displayed names.
#[allow(clippy::too_many_arguments)]
pub fn draw_picker(
    buf: &mut [u32],
    w: usize,
    h: usize,
    names: &[String],
    sel: usize,
    current: Option<usize>,
    strip_ext: &str,
) {
    // Dim the live frame so the text reads clearly.
    for p in buf.iter_mut() {
        *p = dim(*p, 0.30);
    }

    let scale = 2usize;
    let row_h = (font::GLYPH_H * scale + 6) as i32;
    let pad = 14i32;
    let x0 = pad;
    let mut y = pad;

    font::draw_text(buf, w, h, x0, y, "PRESETS", 0x00FF_FFFF, scale);
    font::draw_text(
        buf,
        w,
        h,
        x0,
        y + row_h,
        "up/down select  enter load  <- -> cycle  r/space random  tab close",
        0x0080_8080,
        1,
    );
    y += row_h + row_h;

    if names.is_empty() {
        font::draw_text(buf, w, h, x0, y, "(no presets found)", 0x00C0_C0C0, scale);
        return;
    }

    // Window the list so `sel` stays visible if it ever exceeds the height.
    let visible = (((h as i32 - y) / row_h).max(1)) as usize;
    let first = sel.saturating_sub(visible.saturating_sub(1) / 2);
    let first = first.min(names.len().saturating_sub(visible));

    for (row, (i, name)) in names
        .iter()
        .enumerate()
        .skip(first)
        .take(visible)
        .enumerate()
    {
        let ry = y + row as i32 * row_h;
        if i == sel {
            fill_rect(
                buf,
                w,
                h,
                x0 - 6,
                ry - 3,
                (w as i32 - 2 * x0 + 12).max(0),
                row_h,
                0x0028_3848,
            );
        }
        let label = name.strip_suffix(strip_ext).unwrap_or(name);
        let loaded = Some(i) == current;
        let prefix = if loaded { "> " } else { "  " };
        let color = if i == sel {
            0x00FF_FFFF
        } else if loaded {
            0x0060_FF90
        } else {
            0x00B0_B0B0
        };
        font::draw_text(buf, w, h, x0, ry, &format!("{prefix}{label}"), color, scale);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn toast_draws_into_bottom_left_without_touching_the_top() {
        let (w, h) = (320usize, 240usize);
        let mut buf = vec![0u32; w * h];
        draw_toast(&mut buf, w, h, "my preset");
        // Backing bar + glyphs land in the bottom-left quadrant…
        let bottom_left = (h / 2..h).any(|y| (0..w / 2).any(|x| buf[y * w + x] != 0));
        assert!(bottom_left, "toast drew nothing");
        // …and the rest of the frame is untouched.
        assert!((0..h / 2).all(|y| (0..w).all(|x| buf[y * w + x] == 0)));
    }

    #[test]
    fn toast_clips_on_a_tiny_buffer() {
        let (w, h) = (8usize, 8usize);
        let mut buf = vec![0u32; w * h];
        // Must not panic even when the text is far wider than the buffer.
        draw_toast(&mut buf, w, h, "a very long preset name that cannot fit");
    }
}
