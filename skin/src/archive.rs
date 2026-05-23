//! `.wsz` archive access.
//!
//! Handles the real-world quirks of the skin corpus:
//! 1. **Case-insensitive lookup** — `MAIN.BMP` / `Main.bmp` / `main.bmp` all resolve.
//! 2. **Subfolder nesting** — some archives wrap every asset in a top folder, so
//!    entries are keyed by *basename*, not full path.
//! 3. Missing files are simply absent from the map; callers decide on fallbacks.

use std::collections::HashMap;
use std::io::{Cursor, Read};
use std::path::Path;

use crate::SkinError;

/// A loaded skin archive: entry bytes keyed by lowercased basename.
#[derive(Debug, Default)]
pub struct WszArchive {
    files: HashMap<String, Vec<u8>>,
}

impl WszArchive {
    /// Load from raw `.wsz` bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, SkinError> {
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes))?;
        let mut files = HashMap::new();
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i)?;
            if entry.is_dir() {
                continue;
            }
            let key = basename(entry.name()).to_ascii_lowercase();
            if key.is_empty() {
                continue;
            }
            let mut buf = Vec::with_capacity(entry.size() as usize);
            entry.read_to_end(&mut buf)?;
            // Last entry wins on a basename collision; skins don't rely on dupes.
            files.insert(key, buf);
        }
        Ok(Self { files })
    }

    /// Load from a `.wsz` file on disk.
    pub fn from_path(path: impl AsRef<Path>) -> Result<Self, SkinError> {
        Self::from_bytes(&std::fs::read(path)?)
    }

    /// Fetch an entry by filename, case-insensitively and ignoring any directory prefix.
    pub fn get(&self, name: &str) -> Option<&[u8]> {
        self.files
            .get(&basename(name).to_ascii_lowercase())
            .map(Vec::as_slice)
    }

    /// Whether an entry with the given (case-insensitive, basename) name exists.
    pub fn contains(&self, name: &str) -> bool {
        self.files
            .contains_key(&basename(name).to_ascii_lowercase())
    }

    /// Number of (non-directory) entries.
    pub fn len(&self) -> usize {
        self.files.len()
    }

    /// Whether the archive has no file entries.
    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }
}

/// Strip directory components (both `/` and `\`), returning the bare filename.
fn basename(name: &str) -> &str {
    name.rsplit(['/', '\\']).next().unwrap_or(name)
}

#[cfg(test)]
mod tests {
    use super::basename;

    #[test]
    fn basename_strips_both_separators() {
        assert_eq!(basename("main.bmp"), "main.bmp");
        assert_eq!(basename("hitachi_v11e/main.bmp"), "main.bmp");
        assert_eq!(basename("a\\b\\MAIN.BMP"), "MAIN.BMP");
    }
}
