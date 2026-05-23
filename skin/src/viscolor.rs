//! `viscolor.txt` parsing — the 24-entry visualizer palette.
//!
//! Mirrors Webamp's `parseViscolors`: start from the base-skin default palette,
//! then overwrite the i-th color with the i-th line that begins with an
//! `R,G,B` triple (commas optional). Lines that don't start with a number
//! (comments, blanks) are skipped, leaving that slot at its default. A missing
//! `viscolor.txt` therefore yields [`DEFAULT`] unchanged.

/// An 8-bit RGB color.
pub type Rgb = [u8; 3];

/// Number of palette entries Winamp's visualizer uses.
pub const COUNT: usize = 24;

/// The base-skin default palette (from `base-2.91`'s `VISCOLOR.TXT`):
/// index 0 background, 1 dot grey, 2–17 spectrum top→bottom, 18–22 oscilloscope,
/// 23 analyzer peak dots.
pub const DEFAULT: [Rgb; COUNT] = [
    [0, 0, 0],
    [24, 33, 41],
    [239, 49, 16],
    [206, 41, 16],
    [214, 90, 0],
    [214, 102, 0],
    [214, 115, 0],
    [198, 123, 8],
    [222, 165, 24],
    [214, 181, 33],
    [189, 222, 41],
    [148, 222, 33],
    [41, 206, 16],
    [50, 190, 16],
    [57, 181, 16],
    [49, 156, 8],
    [41, 148, 0],
    [24, 132, 8],
    [255, 255, 255],
    [214, 214, 222],
    [181, 189, 189],
    [160, 170, 175],
    [148, 156, 165],
    [150, 150, 150],
];

/// Parse `viscolor.txt` into 24 colors, falling back to [`DEFAULT`] per missing slot.
pub fn parse(text: &str) -> [Rgb; COUNT] {
    let mut colors = DEFAULT;
    let mut i = 0;
    for line in text.lines() {
        if i >= COUNT {
            break;
        }
        if let Some(rgb) = parse_line(line) {
            colors[i] = rgb;
            i += 1;
        }
    }
    colors
}

/// Parse a line that *starts* with an `R,G,B` triple (commas/spaces between),
/// ignoring any trailing comment. Returns `None` if the line doesn't begin with
/// a number.
fn parse_line(line: &str) -> Option<Rgb> {
    let trimmed = line.trim_start();
    if !trimmed.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    let mut nums = trimmed
        .split([',', ' ', '\t'])
        .filter_map(|t| t.trim().parse::<u32>().ok())
        .map(|n| n.min(255) as u8);
    Some([nums.next()?, nums.next()?, nums.next()?])
}

#[cfg(test)]
mod tests {
    use super::{DEFAULT, parse};

    #[test]
    fn parses_triples_and_ignores_comments() {
        let text = "// header comment\n10,20,30 // first\n\n40, 50, 60\n";
        let c = parse(text);
        assert_eq!(c[0], [10, 20, 30]);
        assert_eq!(c[1], [40, 50, 60]);
        // Untouched slots keep the default.
        assert_eq!(c[2], DEFAULT[2]);
    }

    #[test]
    fn empty_yields_default() {
        assert_eq!(parse(""), DEFAULT);
    }

    #[test]
    fn clamps_out_of_range() {
        assert_eq!(parse("300,0,0")[0], [255, 0, 0]);
    }
}
