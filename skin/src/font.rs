//! Bitmap font (`TEXT.BMP`): a 5×6 glyph grid, single-case.
//!
//! Source of truth for the layout is Webamp's `FONT_LOOKUP`. Each character maps
//! to a `(row, col)` cell; the glyph rect is `(col*W, row*H, W, H)` in `TEXT.BMP`.
//! Glyphs are light-on-dark in the BMP; callers that want to tint/recolor should
//! color-key the sheet to an alpha mask first (the app does this on upload).

/// Glyph cell width in pixels.
pub const CHAR_W: u32 = 5;
/// Glyph cell height in pixels.
pub const CHAR_H: u32 = 6;
/// Sheet filename holding the font.
pub const SHEET: &str = "TEXT.BMP";

/// `(row, col)` of `ch` in the font grid, or `None` if unsupported.
/// Letters are case-insensitive (the font is single-case).
fn cell(ch: char) -> Option<(u32, u32)> {
    let c = ch.to_ascii_lowercase();
    let cell = match c {
        'a'..='z' => (0, c as u32 - 'a' as u32),
        '0'..='9' => (1, c as u32 - '0' as u32),
        '"' => (0, 26),
        '@' => (0, 27),
        ' ' => (0, 30),
        '.' => (1, 11),
        ':' => (1, 12),
        '(' => (1, 13),
        ')' => (1, 14),
        '-' => (1, 15),
        '\'' => (1, 16),
        '!' => (1, 17),
        '_' => (1, 18),
        '+' => (1, 19),
        '\\' => (1, 20),
        '/' => (1, 21),
        '[' | '<' | '{' => (1, 22),
        ']' | '>' | '}' => (1, 23),
        '^' => (1, 24),
        '&' => (1, 25),
        '%' => (1, 26),
        ',' => (1, 27),
        '=' => (1, 28),
        '$' => (1, 29),
        '#' => (1, 30),
        '?' => (2, 3),
        '*' => (2, 4),
        _ => return None,
    };
    Some(cell)
}

/// The glyph rect `(x, y, w, h)` for `ch` in [`SHEET`]. Unsupported characters
/// fall back to the space glyph so text still advances.
pub fn glyph(ch: char) -> (u32, u32, u32, u32) {
    let (row, col) = cell(ch).unwrap_or((0, 30)); // space
    (col * CHAR_W, row * CHAR_H, CHAR_W, CHAR_H)
}

#[cfg(test)]
mod tests {
    use super::{CHAR_H, CHAR_W, glyph};

    #[test]
    fn letters_are_case_insensitive() {
        assert_eq!(glyph('a'), glyph('A'));
        assert_eq!(glyph('a'), (0, 0, CHAR_W, CHAR_H));
    }

    #[test]
    fn digits_and_unknown() {
        assert_eq!(glyph('0'), (0, CHAR_H, CHAR_W, CHAR_H)); // row 1
        // Unknown char → space cell (row 0, col 30).
        assert_eq!(glyph('\u{1F600}'), (30 * CHAR_W, 0, CHAR_W, CHAR_H));
    }
}
