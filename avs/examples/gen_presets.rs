//! Generate the bundled `.avs` preset files from the [`avs::builtin_presets`]
//! specs. Run after editing the specs; **commit** the output.
//!
//! Usage: `cargo run -p avs --example gen_presets [out_dir]`
//! Default out_dir is `avs/presets` relative to the crate (the embedded +
//! shipped location). The files are then `include_bytes!`-embedded by
//! `avs/src/seed.rs` and copied by the deploy/install scripts.

use std::path::PathBuf;

use avs::builder::write_preset;
use avs::builtin_presets::presets;

fn main() {
    let out_dir = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("presets"));
    std::fs::create_dir_all(&out_dir).expect("create presets dir");

    for (name, spec) in presets() {
        let bytes = write_preset(&spec);
        let path = out_dir.join(format!("{name}.avs"));
        std::fs::write(&path, &bytes).unwrap_or_else(|e| panic!("write {}: {e}", path.display()));
        println!("wrote {} ({} bytes)", path.display(), bytes.len());
    }
    println!("done — {} presets", presets().len());
}
