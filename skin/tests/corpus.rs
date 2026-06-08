//! Integration tests over the real `.wsz` corpus in `skins/`.
//!
//! These lock in the three loader quirks the corpus exercises: case-insensitive
//! filename lookup, basename resolution through subfolders, and graceful
//! fallback when optional files are missing.

use std::path::{Path, PathBuf};

use skin::Skin;

const CORPUS: &[&str] = &[
    "base-2.91.wsz",
    "3_Micron2winamp.wsz",
    "hitachi_v11e.wsz",
    "Sony_Esprit.wsz",
    "Winamp3_Classified_v5.5.wsz",
    "Winamp5_Classified_v5.5.wsz",
];

fn skins_dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("workspace root")
        .join("skins")
}

/// Resolve a corpus skin's path, or `None` when it isn't on disk. Skins are
/// copyrighted and not committed (see `skins/README.md`); a fresh clone only has
/// what `scripts/fetch-skins.sh` pulls. Tests skip absent skins rather than fail.
fn skin_file(name: &str) -> Option<PathBuf> {
    let path = skins_dir().join(name);
    if path.exists() {
        Some(path)
    } else {
        eprintln!("skipping {name}: not present — run scripts/fetch-skins.sh");
        None
    }
}

#[test]
fn every_corpus_skin_loads_with_a_populated_atlas() {
    for name in CORPUS {
        let Some(path) = skin_file(name) else {
            continue;
        };
        let skin = Skin::load(path).unwrap_or_else(|e| panic!("failed to load {name}: {e}"));
        assert!(
            !skin.bitmaps.is_empty(),
            "{name} produced an empty sprite atlas"
        );
        assert_eq!(
            skin.viscolor.len(),
            24,
            "{name} viscolor must be 24 entries"
        );
    }
}

#[test]
fn quirk_case_insensitive_lookup() {
    // base-2.91 stores `MAIN.BMP` (upper); 3_Micron2winamp stores `Main.bmp` (mixed).
    // Both must resolve under the canonical `MAIN.BMP` key.
    for name in ["base-2.91.wsz", "3_Micron2winamp.wsz"] {
        let Some(path) = skin_file(name) else {
            continue;
        };
        let skin = Skin::load(path).unwrap();
        assert!(
            skin.bitmap("MAIN.BMP").is_some(),
            "{name}: MAIN.BMP not resolved case-insensitively"
        );
    }
}

#[test]
fn quirk_subfolder_resolved_by_basename() {
    // hitachi_v11e wraps every asset under `hitachi_v11e/`.
    let Some(path) = skin_file("hitachi_v11e.wsz") else {
        return;
    };
    let skin = Skin::load(path).unwrap();
    assert!(
        skin.bitmap("MAIN.BMP").is_some(),
        "nested MAIN.BMP not resolved by basename"
    );
    assert!(skin.archive.get("region.txt").is_some());
}

#[test]
fn quirk_missing_files_fall_back() {
    // 3_Micron2winamp ships no region.txt and no BALANCE.BMP.
    let Some(path) = skin_file("3_Micron2winamp.wsz") else {
        return;
    };
    let skin = Skin::load(path).unwrap();
    assert!(skin.region.is_empty(), "expected no region polygons");
    assert!(
        skin.bitmap("BALANCE.BMP").is_none(),
        "BALANCE.BMP should be absent in this skin"
    );
    // But the skin still loaded usable sprites and a palette.
    assert!(skin.bitmap("MAIN.BMP").is_some());
}

#[test]
fn base_skin_region_txt_is_all_comments_so_falls_back() {
    // base-2.91's region.txt is the documented template — every line is a `;`
    // comment, so it defines no polygons and the window stays rectangular.
    let Some(path) = skin_file("base-2.91.wsz") else {
        return;
    };
    let skin = Skin::load(path).unwrap();
    assert!(
        skin.region.is_empty(),
        "base skin's commented-out region.txt should yield no polygons"
    );
    // Its viscolor index 0 is black (the canonical background entry).
    assert_eq!(skin.viscolor[0], [0, 0, 0]);
}

#[test]
fn real_region_parses_into_polygons() {
    // Sony_Esprit defines [Normal] with NumPoints=4,4,4 → three 4-vertex polygons.
    let Some(path) = skin_file("Sony_Esprit.wsz") else {
        return;
    };
    let skin = Skin::load(path).unwrap();
    let normal = skin
        .region
        .section("normal")
        .expect("Sony_Esprit defines a Normal region");
    assert_eq!(normal.len(), 3, "expected three polygons");
    assert!(
        normal.iter().all(|p| p.len() == 4),
        "each polygon has 4 vertices"
    );
    assert_eq!(normal[0][0], (0, 0));
}

#[test]
fn region_coverage_mask_shapes_real_skins() {
    // Winamp5_Classified has rounded corners (stepped polygons), so its 275×116
    // coverage mask must leave the very corners uncovered while the centre is in.
    let Some(path) = skin_file("Winamp5_Classified_v5.5.wsz") else {
        return;
    };
    let skin = Skin::load(path).unwrap();
    let mask = skin
        .region
        .coverage_mask("normal", 275, 116)
        .expect("Classified defines a Normal region");
    let at = |x: u32, y: u32| mask[(y * 275 + x) as usize];
    assert_eq!(at(137, 58), 255, "window centre is inside the shape");
    assert_eq!(at(0, 0), 0, "top-left corner is carved out (rounded)");
    let carved = mask.iter().filter(|&&c| c == 0).count();
    assert!(carved > 0, "rounded corners should carve some pixels");
    assert!(
        carved < mask.len() / 2,
        "most of the window should still be inside"
    );

    // base-2.91's region.txt is entirely commented out ⇒ no polygons ⇒ no mask
    // (rectangular fallback).
    if let Some(base) = skin_file("base-2.91.wsz") {
        let plain = Skin::load(base).unwrap();
        assert!(plain.region.coverage_mask("normal", 275, 116).is_none());
    }
}
