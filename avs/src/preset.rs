//! `.avs` binary preset loader.
//!
//! Format (Nullsoft AVS 0.2): the 24-byte signature, then the root effect
//! list's children written back-to-back to EOF. Each component is
//! `i32 id` (`-2`/`0xfffffffe` ⇒ a 32-byte APE id string follows, otherwise a
//! builtin index), `i32 size`, then `size` bytes of component-specific config.
//! Unknown components are skipped (their `size` bytes consumed) so partially
//! supported presets still load.
//!
//! NOTE: per-component config byte layouts are being ported from each
//! `r_*.cpp`. Components whose config isn't parsed yet are constructed with
//! sensible defaults (or skipped), which is why this degrades gracefully.

use std::path::Path;

use crate::effect::{Effect, EffectList};
use crate::effects::Superscope;

/// The 0.2 preset signature (`"Nullsoft AVS Preset 0.2"` + `0x1A`).
pub const SIGNATURE: &[u8] = b"Nullsoft AVS Preset 0.2\x1a";

struct Reader<'a> {
    b: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(b: &'a [u8]) -> Self {
        Self { b, pos: 0 }
    }
    fn remaining(&self) -> usize {
        self.b.len().saturating_sub(self.pos)
    }
    fn i32(&mut self) -> Option<i32> {
        if self.remaining() < 4 {
            return None;
        }
        let v = i32::from_le_bytes(self.b[self.pos..self.pos + 4].try_into().unwrap());
        self.pos += 4;
        Some(v)
    }
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        if self.remaining() < n {
            return None;
        }
        let s = &self.b[self.pos..self.pos + n];
        self.pos += n;
        Some(s)
    }
}

/// Load + parse a `.avs` file into a runnable effect list.
pub fn load_file(path: &Path) -> Result<EffectList, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    parse(&bytes)
}

/// Parse `.avs` bytes into the root effect list.
pub fn parse(bytes: &[u8]) -> Result<EffectList, String> {
    if !bytes.starts_with(SIGNATURE) {
        return Err("not a Nullsoft AVS 0.2 preset (bad signature)".into());
    }
    let mut r = Reader::new(&bytes[SIGNATURE.len()..]);
    let mut list = EffectList::new();
    let mut parsed_any = false;
    while r.remaining() >= 8 {
        let id = match r.i32() {
            Some(v) => v,
            None => break,
        };
        // APE / DLL component: a 32-byte id string follows the marker.
        let _ape_id = if id == -2 {
            r.take(32).map(|s| String::from_utf8_lossy(s).to_string())
        } else {
            None
        };
        let size = match r.i32() {
            Some(v) if v >= 0 => v as usize,
            _ => break,
        };
        let Some(cfg) = r.take(size) else { break };
        if let Some(effect) = build_builtin(id, cfg) {
            list.push(effect);
            parsed_any = true;
        }
        // else: unknown/unsupported component — already skipped via take(size).
    }
    if !parsed_any {
        return Err("no supported components in preset".into());
    }
    Ok(list)
}

/// Map a builtin component id to an effect. Returns `None` for ids not yet
/// supported (the caller skips them).
///
/// TODO: complete the canonical AVS builtin id table and per-component config
/// parsing. For now a small known set is mapped; everything else is skipped.
fn build_builtin(id: i32, _cfg: &[u8]) -> Option<Box<dyn Effect>> {
    match id {
        // Superscope's builtin index in AVS 2.81 is 36; until configs are
        // parsed we substitute the default scope so the preset shows something.
        36 => Some(Box::new(Superscope::default_scope())),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rejects_bad_signature() {
        assert!(parse(b"not avs").is_err());
    }

    #[test]
    fn accepts_signature_and_skips_unknown() {
        // signature + one unknown component (id 999, size 4, 4 bytes) + a superscope
        let mut v = SIGNATURE.to_vec();
        v.extend_from_slice(&999i32.to_le_bytes());
        v.extend_from_slice(&4i32.to_le_bytes());
        v.extend_from_slice(&[0, 0, 0, 0]);
        v.extend_from_slice(&36i32.to_le_bytes());
        v.extend_from_slice(&0i32.to_le_bytes());
        let list = parse(&v).expect("parse");
        assert_eq!(list.effects.len(), 1, "unknown skipped, superscope kept");
    }
}
