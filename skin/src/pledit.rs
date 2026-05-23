//! `pledit.txt` parsing — playlist-window colors and font.
//!
//! The `[Text]` section carries `#RRGGBB` colors (`Normal`, `Current`,
//! `NormalBG`, `SelectedBG`) and a `Font` name. Missing keys fall back to the
//! classic green-on-black defaults.

use crate::ini;
use crate::viscolor::Rgb;

/// Playlist-window text styling.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PlEdit {
    /// Normal track text color.
    pub normal: Rgb,
    /// Currently-playing track text color.
    pub current: Rgb,
    /// Playlist background color.
    pub normal_bg: Rgb,
    /// Selected-row background color.
    pub selected_bg: Rgb,
    /// Font family name.
    pub font: String,
}

impl Default for PlEdit {
    fn default() -> Self {
        Self {
            normal: [0x00, 0xFF, 0x00],
            current: [0xFF, 0xFF, 0xFF],
            normal_bg: [0x00, 0x00, 0x00],
            selected_bg: [0x00, 0x00, 0xC6],
            font: "Arial".to_string(),
        }
    }
}

impl PlEdit {
    /// Parse `pledit.txt`, using defaults for any absent or malformed values.
    pub fn parse(text: &str) -> Self {
        let ini = ini::parse(text);
        let mut out = Self::default();
        let Some(t) = ini.get("text") else {
            return out;
        };
        if let Some(c) = t.get("normal").and_then(|s| parse_hex(s)) {
            out.normal = c;
        }
        if let Some(c) = t.get("current").and_then(|s| parse_hex(s)) {
            out.current = c;
        }
        if let Some(c) = t.get("normalbg").and_then(|s| parse_hex(s)) {
            out.normal_bg = c;
        }
        if let Some(c) = t.get("selectedbg").and_then(|s| parse_hex(s)) {
            out.selected_bg = c;
        }
        if let Some(f) = t.get("font").filter(|s| !s.is_empty()) {
            out.font = f.clone();
        }
        out
    }
}

/// Parse a `#RRGGBB` or `RRGGBB` hex color.
fn parse_hex(s: &str) -> Option<Rgb> {
    let h = s.trim().strip_prefix('#').unwrap_or(s.trim());
    if h.len() != 6 || !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let v = u32::from_str_radix(h, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

#[cfg(test)]
mod tests {
    use super::{PlEdit, parse_hex};

    #[test]
    fn parses_hex_with_and_without_hash() {
        assert_eq!(parse_hex("#FF8000"), Some([0xFF, 0x80, 0x00]));
        assert_eq!(parse_hex("00ff00"), Some([0, 255, 0]));
        assert_eq!(parse_hex("nope"), None);
    }

    #[test]
    fn missing_keys_fall_back_to_defaults() {
        let p = PlEdit::parse("[Text]\nNormal=#123456\n");
        assert_eq!(p.normal, [0x12, 0x34, 0x56]);
        assert_eq!(p.current, PlEdit::default().current);
        assert_eq!(p.font, "Arial");
    }
}
