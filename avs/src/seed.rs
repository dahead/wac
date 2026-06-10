//! Self-seeding of the bundled presets. The generated `.avs` files (see the
//! `gen_presets` example) are embedded here via `include_bytes!` and written
//! into the user's presets directory on first run, so the picker has content
//! out of the box — even for `cargo run -p app` with no install step. The
//! deploy/install scripts also ship the same files; whichever lands first wins
//! (existing files are never overwritten).

use std::path::Path;

/// Bundled presets as `(filename, bytes)`. Paths are relative to this source
/// file, so they resolve to `avs/presets/*.avs` (committed, generated output).
pub const BUNDLED: &[(&str, &[u8])] = &[
    (
        "01-oscilloscope.avs",
        include_bytes!("../presets/01-oscilloscope.avs"),
    ),
    (
        "02-spectrum.avs",
        include_bytes!("../presets/02-spectrum.avs"),
    ),
    (
        "03-lissajous.avs",
        include_bytes!("../presets/03-lissajous.avs"),
    ),
    (
        "04-spiral-beat.avs",
        include_bytes!("../presets/04-spiral-beat.avs"),
    ),
    ("05-vortex.avs", include_bytes!("../presets/05-vortex.avs")),
    ("06-tunnel.avs", include_bytes!("../presets/06-tunnel.avs")),
];

/// Write any missing bundled preset into `dir` (creating it). Existing files —
/// including ones the user edited — are left untouched. Errors are ignored:
/// seeding is best-effort and a read-only dir simply yields no bundled presets.
pub fn seed_dir(dir: &Path) {
    if std::fs::create_dir_all(dir).is_err() {
        return;
    }
    for (name, bytes) in BUNDLED {
        let path = dir.join(name);
        if !path.exists() {
            let _ = std::fs::write(&path, bytes);
        }
    }
}
