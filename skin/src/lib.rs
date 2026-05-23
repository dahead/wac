//! Winamp `.wsz` skin loading (phase: Unpack).
//!
//! Unzips skin archives, decodes the BMP sprites, and parses `region.txt`,
//! `pledit.txt`, and `viscolor.txt` into the sprite atlas and coordinate tables.
//!
//! Loader requirements proven against the `skins/` test corpus: filename lookup
//! is case-insensitive, files are resolved by basename (some archives nest assets
//! in a subfolder), and missing optional files fall back gracefully.
