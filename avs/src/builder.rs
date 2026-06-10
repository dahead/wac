//! `.avs` binary preset **writer** — the inverse of [`crate::preset`].
//!
//! Presets are authored as a list of [`Component`]s (a small data spec) and
//! serialized to the Nullsoft AVS 0.2 byte format that [`crate::preset::parse`]
//! reads back. Only the components whose config the reader fully round-trips are
//! modelled with fields — Superscope (id 36), Dynamic Movement (id 43), and
//! Movement custom-EEL (id 15). Every other component is emitted as a [`Raw`]
//! id + raw config bytes (typically empty, since the reader ignores the config
//! of the default-constructed effects).
//!
//! Byte layout mirrors `preset.rs` exactly: 4-byte LE ints, the flag=1
//! length-prefixed string form (`load_string`: an i32 length then that many
//! bytes including a trailing NUL), and colours stored AVS-style as
//! `0x00BBGGRR`.
//!
//! [`Raw`]: Component::Raw

use crate::preset::SIGNATURE;

/// Component id at/above which a 32-byte APE id string follows (see the reader).
/// All components we emit are builtins below this, so we never write an APE id.
#[allow(dead_code)]
const DLLRENDERBASE: i32 = 16384;

/// Movement's "custom EEL" effect index (see `parse_movement`).
const TRANS_CUSTOM: i32 = 32767;

// Builtin component ids (from the `initfx` order in `preset::build_builtin`).
const ID_MOVEMENT: i32 = 15;
const ID_SUPERSCOPE: i32 = 36;
const ID_DYNAMIC_MOVEMENT: i32 = 43;

/// One serializable preset component.
#[derive(Debug, Clone)]
pub enum Component {
    /// Superscope (id 36) — the EEL-driven scope renderer.
    Superscope {
        point: String,
        frame: String,
        beat: String,
        init: String,
        /// Palette colours as internal `0x00RRGGBB` (written AVS-style).
        colors: Vec<u32>,
        /// AVS `which_ch`: bit 2 = spectrum, bits 0–1 = channel (0 L, 1 R, 2 centre).
        which_ch: i32,
        /// `true` draws connected lines, `false` draws dots.
        lines: bool,
    },
    /// Dynamic Movement (id 43) — per-frame EEL mesh warp.
    DynamicMovement {
        point: String,
        frame: String,
        beat: String,
        init: String,
        subpixel: bool,
        rect: bool,
        xres: i32,
        yres: i32,
        blend: bool,
        wrap: bool,
        nomove: bool,
    },
    /// Movement (id 15) custom-EEL transform.
    MovementCustom {
        code: String,
        rect: bool,
        subpixel: bool,
        wrap: bool,
        blend: bool,
    },
    /// Any other builtin: an id plus raw config bytes. The reader ignores the
    /// config of these (default-constructed), so `cfg` is normally empty.
    Raw { id: i32, cfg: Vec<u8> },
}

impl Component {
    /// A no-config builtin (empty config bytes) by id — e.g. FadeOut (3),
    /// Blur (6), ClearScreen (25), Invert (37), Mirror (26), SimpleSpectrum (0).
    pub fn raw(id: i32) -> Self {
        Component::Raw {
            id,
            cfg: Vec::new(),
        }
    }

    /// Serialize this component (id + size-framed config) into `out`.
    fn write(&self, out: &mut Vec<u8>) {
        match self {
            Component::Superscope {
                point,
                frame,
                beat,
                init,
                colors,
                which_ch,
                lines,
            } => {
                let mut cfg = Vec::new();
                write_four_strings(&mut cfg, point, frame, beat, init);
                put_i32(&mut cfg, *which_ch);
                put_i32(&mut cfg, colors.len() as i32);
                for &c in colors {
                    put_i32(&mut cfg, to_avs_color(c));
                }
                put_i32(&mut cfg, if *lines { 1 } else { 0 });
                write_component(out, ID_SUPERSCOPE, &cfg);
            }
            Component::DynamicMovement {
                point,
                frame,
                beat,
                init,
                subpixel,
                rect,
                xres,
                yres,
                blend,
                wrap,
                nomove,
            } => {
                let mut cfg = Vec::new();
                write_four_strings(&mut cfg, point, frame, beat, init);
                put_i32(&mut cfg, *subpixel as i32);
                put_i32(&mut cfg, *rect as i32);
                put_i32(&mut cfg, *xres);
                put_i32(&mut cfg, *yres);
                put_i32(&mut cfg, *blend as i32);
                put_i32(&mut cfg, *wrap as i32);
                put_i32(&mut cfg, 0); // buffern (ignored by the reader)
                put_i32(&mut cfg, *nomove as i32);
                write_component(out, ID_DYNAMIC_MOVEMENT, &cfg);
            }
            Component::MovementCustom {
                code,
                rect,
                subpixel,
                wrap,
                blend,
            } => {
                let mut cfg = Vec::new();
                put_i32(&mut cfg, TRANS_CUSTOM);
                cfg.push(1u8); // length-prefixed string flag
                put_string(&mut cfg, code);
                put_i32(&mut cfg, *blend as i32);
                put_i32(&mut cfg, 0); // sourcemapped (unused)
                put_i32(&mut cfg, *rect as i32);
                put_i32(&mut cfg, *subpixel as i32);
                put_i32(&mut cfg, *wrap as i32);
                write_component(out, ID_MOVEMENT, &cfg);
            }
            Component::Raw { id, cfg } => write_component(out, *id, cfg),
        }
    }
}

/// Serialize a full preset (signature + root list header + components) to bytes
/// parseable by [`crate::preset::parse`].
pub fn write_preset(components: &[Component]) -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(SIGNATURE);
    out.push(0); // root effect-list mode byte (no 0x80 extension)
    for c in components {
        c.write(&mut out);
    }
    out
}

/// Frame one component: `i32 id`, `i32 size`, then `size` config bytes.
fn write_component(out: &mut Vec<u8>, id: i32, cfg: &[u8]) {
    put_i32(out, id);
    put_i32(out, cfg.len() as i32);
    out.extend_from_slice(cfg);
}

/// Write the `point/frame/beat/init` block in the flag=1 length-prefixed form
/// that `preset::read_four_strings` reads.
fn write_four_strings(out: &mut Vec<u8>, point: &str, frame: &str, beat: &str, init: &str) {
    out.push(1u8); // length-prefixed flag
    put_string(out, point);
    put_string(out, frame);
    put_string(out, beat);
    put_string(out, init);
}

/// `load_string` inverse: an i32 length (including the trailing NUL) then the
/// bytes and a NUL terminator.
fn put_string(out: &mut Vec<u8>, s: &str) {
    let bytes = s.as_bytes();
    put_i32(out, bytes.len() as i32 + 1);
    out.extend_from_slice(bytes);
    out.push(0);
}

fn put_i32(out: &mut Vec<u8>, v: i32) {
    out.extend_from_slice(&v.to_le_bytes());
}

/// Convert internal `0x00RRGGBB` to the AVS/Win32 `0x00BBGGRR` the reader's
/// `avs_color` inverts.
fn to_avs_color(c: u32) -> i32 {
    let r = (c >> 16) & 0xff;
    let g = (c >> 8) & 0xff;
    let b = c & 0xff;
    ((b << 16) | (g << 8) | r) as i32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::preset;

    #[test]
    fn superscope_round_trips() {
        let spec = vec![
            Component::raw(3), // FadeOut
            Component::Superscope {
                point: "x=i*2-1; y=v*0.7; drawmode=1".into(),
                frame: String::new(),
                beat: String::new(),
                init: "n=512".into(),
                colors: vec![0x0033_FF66, 0x0000_88FF],
                which_ch: 2,
                lines: true,
            },
        ];
        let bytes = write_preset(&spec);
        let list = preset::parse(&bytes).expect("parse written preset");
        let names: Vec<&str> = list.effects.iter().map(|e| e.name()).collect();
        assert_eq!(
            names.len(),
            2,
            "FadeOut + Superscope survive, got {names:?}"
        );
        assert_eq!(names[1], "Superscope", "second component is the Superscope");
    }

    #[test]
    fn dynamic_movement_and_movement_round_trip() {
        let spec = vec![
            Component::DynamicMovement {
                point: "r=r+0.02; d=d*0.99".into(),
                frame: String::new(),
                beat: String::new(),
                init: String::new(),
                subpixel: true,
                rect: false,
                xres: 16,
                yres: 16,
                blend: false,
                wrap: false,
                nomove: false,
            },
            Component::MovementCustom {
                code: "x=x*0.99; y=y*0.99".into(),
                rect: true,
                subpixel: true,
                wrap: false,
                blend: false,
            },
        ];
        let bytes = write_preset(&spec);
        let list = preset::parse(&bytes).expect("parse");
        assert_eq!(list.effects.len(), 2, "both components survive round-trip");
    }

    #[test]
    fn color_conversion_is_inverse() {
        // internal RRGGBB 0x00112233 -> AVS BBGGRR 0x00332211
        assert_eq!(to_avs_color(0x0011_2233) as u32, 0x0033_2211);
    }
}
