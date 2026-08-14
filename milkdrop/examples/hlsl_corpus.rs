//! Translator coverage over a local directory of `.milk` presets (presets
//! are copyrighted — supply your own, nothing is committed). For every MD2
//! shader block found, run the HLSL→WGSL translator and naga-validate the
//! assembled module; print per-stage results and a summary.
//!
//! Usage: cargo run -p milkdrop --example hlsl_corpus -- <dir>

use milkdrop::gpu::md2_wgsl;
use milkdrop::{hlsl, preset};

fn check(
    kind: &str,
    warp: bool,
    text: &str,
    name: &str,
    stats: &mut (u32, u32),
    texs: &mut Vec<hlsl::TexRef>,
) {
    if text.trim().is_empty() {
        return;
    }
    match hlsl::translate_collect(text, texs) {
        Ok(body) => {
            let src = md2_wgsl::assemble(warp, &body, texs.len());
            #[allow(clippy::result_large_err)]
            let validated = naga::front::wgsl::parse_str(&src).map(|m| {
                naga::valid::Validator::new(Default::default(), naga::valid::Capabilities::all())
                    .validate(&m)
                    .map(|_| ())
            });
            match validated {
                Ok(Ok(())) => stats.0 += 1,
                Ok(Err(e)) => {
                    stats.1 += 1;
                    println!("VALIDATE FAIL {kind} {name}: {e:?}");
                    if std::env::var_os("DUMP").is_some() {
                        for (i, l) in src.lines().enumerate() {
                            println!("{:4} {l}", i + 1);
                        }
                    }
                }
                Err(e) => {
                    stats.1 += 1;
                    println!("WGSL-PARSE FAIL {kind} {name}: {e}");
                }
            }
        }
        Err(e) => {
            stats.1 += 1;
            println!("TRANSLATE FAIL {kind} {name}: {e}");
        }
    }
}

fn main() {
    let dir = std::env::args().nth(1).expect("usage: hlsl_corpus <dir>");
    let mut warp_stats = (0u32, 0u32);
    let mut comp_stats = (0u32, 0u32);
    let mut md1 = 0;
    let mut entries: Vec<_> = std::fs::read_dir(&dir)
        .expect("read dir")
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension()
                .is_some_and(|x| x.eq_ignore_ascii_case("milk"))
        })
        .collect();
    entries.sort();
    for path in &entries {
        let Ok(text) = std::fs::read_to_string(path) else {
            continue;
        };
        let p = preset::parse(&text);
        let name = path.file_name().unwrap().to_string_lossy().to_string();
        if p.ps_versions() == (0, 0) {
            md1 += 1;
            continue;
        }
        // Warp and comp share one custom-texture table, like the renderer.
        let mut texs = Vec::new();
        check(
            "warp",
            true,
            &p.warp_shader,
            &name,
            &mut warp_stats,
            &mut texs,
        );
        check(
            "comp",
            false,
            &p.comp_shader,
            &name,
            &mut comp_stats,
            &mut texs,
        );
    }
    println!(
        "\n{} presets ({md1} MD1) — warp: {}/{} ok, comp: {}/{} ok",
        entries.len(),
        warp_stats.0,
        warp_stats.0 + warp_stats.1,
        comp_stats.0,
        comp_stats.0 + comp_stats.1,
    );
}
