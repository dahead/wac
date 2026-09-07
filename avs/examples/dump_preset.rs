//! Print the component tree of a `.avs` preset (debugging real-world presets).
//! Usage: `cargo run -p avs --example dump_preset -- <preset.avs>`

use avs::effect::EffectList;
use avs::preset;

fn walk(list: &EffectList, depth: usize) {
    let pad = "  ".repeat(depth);
    println!(
        "{pad}[list] effects={} clear_every_frame={} blend={:?}",
        list.effects.len(),
        list.clear_every_frame,
        list.blend
    );
    for e in &list.effects {
        // Nested lists report as "Effect List"; we can't downcast a &dyn Effect
        // without Any, so just print the name (good enough to spot Nop/unknowns).
        println!("{pad}  - {}", e.name());
    }
}

fn main() {
    let path = std::env::args()
        .nth(1)
        .expect("usage: dump_preset <file.avs>");
    let bytes = std::fs::read(&path).expect("read");
    match preset::parse(&bytes) {
        Ok(list) => walk(&list, 0),
        Err(e) => println!("parse error: {e}"),
    }
}
