//! Winamp `.wsz` skin loading (phase: Unpack).
//!
//! [`Skin::load`] unzips a skin archive, decodes its BMP sprites into an atlas,
//! and parses `region.txt`, `viscolor.txt`, and `pledit.txt`. Sprite rects come
//! from [`sprites::SHEETS`] (ported from Webamp).
//!
//! Loader behavior, proven against the `skins/` test corpus: filename lookup is
//! case-insensitive, files are resolved by basename (some archives nest assets in
//! a subfolder), and every optional asset has a graceful fallback — a missing
//! `region.txt` simply yields no polygons (caller uses a rectangular window).

mod archive;
pub mod font;
mod ini;
pub mod pledit;
pub mod region;
pub mod sprites;
pub mod viscolor;

use std::collections::HashMap;

pub use archive::WszArchive;
pub use pledit::PlEdit;
pub use region::Region;
pub use viscolor::Rgb;

/// Errors that abort skin loading. Per-asset decode failures are logged and
/// skipped rather than surfaced here.
#[derive(Debug, thiserror::Error)]
pub enum SkinError {
    #[error("io error: {0}")]
    Io(#[from] std::io::Error),
    #[error("not a valid skin archive: {0}")]
    Zip(#[from] zip::result::ZipError),
}

/// A decoded RGBA bitmap (one skin BMP).
#[derive(Debug, Clone)]
pub struct Bitmap {
    pub width: u32,
    pub height: u32,
    /// Tightly-packed RGBA8, `width * height * 4` bytes.
    pub rgba: Vec<u8>,
}

/// A fully-loaded skin: the decoded sprite atlas plus parsed metadata.
#[derive(Debug)]
pub struct Skin {
    /// Decoded BMPs keyed by sprite-sheet filename (e.g. `"MAIN.BMP"`).
    pub bitmaps: HashMap<&'static str, Bitmap>,
    /// Window-shape polygons (empty ⇒ caller falls back to a rectangle).
    pub region: Region,
    /// 24-entry visualizer palette.
    pub viscolor: [Rgb; viscolor::COUNT],
    /// Playlist-window text styling.
    pub pledit: PlEdit,
    /// The underlying archive, for assets outside the sprite tables (cursors, etc.).
    pub archive: WszArchive,
}

impl Skin {
    /// Load a skin from a `.wsz` file on disk.
    pub fn load(path: impl AsRef<std::path::Path>) -> Result<Self, SkinError> {
        Ok(Self::from_archive(WszArchive::from_path(path)?))
    }

    /// Load a skin from raw `.wsz` bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, SkinError> {
        Ok(Self::from_archive(WszArchive::from_bytes(bytes)?))
    }

    /// Build a [`Skin`] from an already-opened archive, applying fallbacks.
    pub fn from_archive(archive: WszArchive) -> Self {
        let region = archive
            .get("region.txt")
            .map(|b| Region::parse(&text(b)))
            .unwrap_or_default();
        let viscolor = archive
            .get("viscolor.txt")
            .map(|b| viscolor::parse(&text(b)))
            .unwrap_or(viscolor::DEFAULT);
        let pledit = archive
            .get("pledit.txt")
            .map(|b| PlEdit::parse(&text(b)))
            .unwrap_or_default();

        let mut bitmaps = HashMap::new();
        for sheet in sprites::SHEETS {
            let Some(bytes) = archive.get(sheet.file) else {
                continue; // optional sheet absent — fine
            };
            match decode_bmp(bytes) {
                Ok(bmp) => {
                    bitmaps.insert(sheet.file, bmp);
                }
                Err(e) => tracing::warn!(file = sheet.file, error = %e, "skipping undecodable BMP"),
            }
        }

        // The bitmap font sheet isn't part of the sprite SHEETS table, so decode
        // it explicitly.
        if let Some(bytes) = archive.get(font::SHEET)
            && let Ok(bmp) = decode_bmp(bytes)
        {
            bitmaps.insert(font::SHEET, bmp);
        }

        Skin {
            bitmaps,
            region,
            viscolor,
            pledit,
            archive,
        }
    }

    /// The decoded BMP for a sprite-sheet filename, if loaded.
    pub fn bitmap(&self, file: &str) -> Option<&Bitmap> {
        self.bitmaps.get(file)
    }

    /// The EQ graph's vertical line-color gradient (top→bottom), sampled from the
    /// `EQ_GRAPH_LINE_COLORS` strip in EQMAIN. Used to color the response curve
    /// like Winamp (red at the extremes, green through the middle). Empty if the
    /// skin lacks the sheet, so the caller can fall back to a flat color.
    pub fn eq_graph_colors(&self) -> Vec<[u8; 4]> {
        let Some((file, s)) = find_sprite("EQ_GRAPH_LINE_COLORS") else {
            return Vec::new();
        };
        let Some(bmp) = self.bitmap(file) else {
            return Vec::new();
        };
        let mut out = Vec::with_capacity(s.height as usize);
        for row in 0..s.height {
            let (x, y) = (s.x, s.y + row);
            if x >= bmp.width || y >= bmp.height {
                break;
            }
            let i = ((y * bmp.width + x) * 4) as usize;
            out.push([
                bmp.rgba[i],
                bmp.rgba[i + 1],
                bmp.rgba[i + 2],
                bmp.rgba[i + 3],
            ]);
        }
        out
    }
}

/// Find a named sprite across all sheets, returning its source BMP filename and rect.
///
/// Names come from [`sprites::SHEETS`] (e.g. `"MAIN_PLAY_BUTTON"`).
pub fn find_sprite(name: &str) -> Option<(&'static str, sprites::Sprite)> {
    sprites::SHEETS.iter().find_map(|sheet| {
        sheet
            .sprites
            .iter()
            .find(|s| s.name == name)
            .map(|s| (sheet.file, *s))
    })
}

/// Decode skin text (Latin-1/ASCII in practice) lossily into a `String`.
fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// Decode a BMP into RGBA8.
fn decode_bmp(bytes: &[u8]) -> Result<Bitmap, image::ImageError> {
    let img = image::load_from_memory_with_format(bytes, image::ImageFormat::Bmp)?;
    let rgba = img.to_rgba8();
    let (width, height) = rgba.dimensions();
    Ok(Bitmap {
        width,
        height,
        rgba: rgba.into_raw(),
    })
}

#[cfg(test)]
mod tests {
    use super::find_sprite;

    #[test]
    fn finds_known_sprite_with_its_sheet() {
        let (file, sprite) = find_sprite("MAIN_PLAY_BUTTON").expect("play button exists");
        assert_eq!(file, "CBUTTONS.BMP");
        assert_eq!((sprite.width, sprite.height), (23, 18));
        assert!(find_sprite("NONEXISTENT_SPRITE").is_none());
    }
}
