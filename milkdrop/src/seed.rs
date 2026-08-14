//! Self-seeding of the bundled `.milk` presets, written into the user's preset
//! directory on first run (same scheme as the AVS plugin: the committed files
//! under `milkdrop/presets/` are embedded via `include_str!` and shipped by the
//! packaging scripts too; whichever lands first wins — existing files are never
//! overwritten). All are original wac presets — MilkDrop's shipped presets are
//! not redistributed. "wac - shader glow" is a MilkDrop 2 preset (warp +
//! composite pixel shaders; GPU path, falls back to MD1 on the CPU backend).

use std::path::Path;

/// Bundled presets as `(file name, contents)`. Paths are relative to this
/// source file, so they resolve to `milkdrop/presets/*.milk`.
pub const PRESETS: &[(&str, &str)] = &[
    (
        "wac - gentle warp.milk",
        include_str!("../presets/wac - gentle warp.milk"),
    ),
    (
        "wac - tunnel.milk",
        include_str!("../presets/wac - tunnel.milk"),
    ),
    (
        "wac - spin bloom.milk",
        include_str!("../presets/wac - spin bloom.milk"),
    ),
    (
        "wac - orbit glyphs.milk",
        include_str!("../presets/wac - orbit glyphs.milk"),
    ),
    (
        "wac - shader glow.milk",
        include_str!("../presets/wac - shader glow.milk"),
    ),
];

/// Write the bundled presets into `dir` unless already present (never
/// overwrites a user-edited copy).
pub fn seed_dir(dir: &Path) {
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    for (name, body) in PRESETS {
        let path = dir.join(name);
        if !path.exists()
            && let Err(e) = std::fs::write(&path, body)
        {
            tracing::warn!("milkdrop: seeding {name}: {e}");
        }
    }
}
