//! The bundled preset library: ~6 original, audio-reactive AVS presets authored
//! as [`Component`] specs. [`presets`] is the single source of truth — the
//! `gen_presets` example serializes these to `avs/presets/*.avs` (committed and
//! embedded for self-seeding), and the round-trip test parses them back.
//!
//! Design rule: motion is **audio-driven** wherever practical (rotation advanced
//! by spectrum energy / beats, radius scaled by the waveform), so a silent
//! signal looks calm rather than "pulsing to no music". Presets that must move
//! continuously (the zoom tunnel) are clearly the lively ones, not the idle
//! default (see [`crate::engine::AvsEngine::default_preset`]).

use crate::builder::Component;

/// FadeOut (id 3) — trails. The reader builds it at its default fade amount.
fn fade() -> Component {
    Component::raw(3)
}

/// Set Render Mode (id 40): enabled, additive blend, line width 1. The engine's
/// startup default is Replace (as in the original), so every bundled preset
/// asks for the additive glow it was designed around explicitly.
fn additive_render_mode() -> Component {
    Component::Raw {
        id: 40,
        cfg: (0x8001_0001u32 as i32).to_le_bytes().to_vec(),
    }
}

#[allow(clippy::too_many_arguments)]
fn scope(
    point: &str,
    frame: &str,
    beat: &str,
    init: &str,
    colors: &[u32],
    which_ch: i32,
    lines: bool,
) -> Component {
    Component::Superscope {
        point: point.into(),
        frame: frame.into(),
        beat: beat.into(),
        init: init.into(),
        colors: colors.to_vec(),
        which_ch,
        lines,
    }
}

fn dmove(point: &str, frame: &str, init: &str, wrap: bool) -> Component {
    Component::DynamicMovement {
        point: point.into(),
        frame: frame.into(),
        beat: String::new(),
        init: init.into(),
        subpixel: true,
        rect: false, // polar (d, r) coordinates
        xres: 24,
        yres: 24,
        blend: false,
        wrap,
        nomove: false,
    }
}

/// All bundled presets as `(file-stem, components)`. The stem is prefixed with a
/// sort index so the picker lists them in a deliberate order.
pub fn presets() -> Vec<(&'static str, Vec<Component>)> {
    let mut all = vec![
        // Classic waveform line — flat when silent, lively with audio.
        (
            "01-oscilloscope",
            vec![
                fade(),
                scope(
                    "x=i*2-1; y=v*0.8",
                    "",
                    "",
                    "n=512",
                    &[0x0040_FF60, 0x0000_C0FF],
                    2, // centre waveform
                    true,
                ),
            ],
        ),
        // Spectrum envelope rising from the bottom of the screen.
        (
            "02-spectrum",
            vec![
                fade(),
                scope(
                    "x=i*2-1; y=v*1.7-0.9",
                    "",
                    "",
                    "n=256",
                    &[0x00FF_C000, 0x00FF_3000],
                    6, // centre spectrum (bit 2 set)
                    true,
                ),
            ],
        ),
        // A fixed Lissajous curve whose radius swells with the signal.
        (
            "03-lissajous",
            vec![
                fade(),
                scope(
                    "d=0.35+v*0.45; x=cos(i*18.850)*d; y=sin(i*12.566)*d",
                    "",
                    "",
                    "n=512",
                    &[0x00FF_40FF, 0x0040_80FF, 0x0040_FFC0],
                    2,
                    true,
                ),
            ],
        ),
        // Spiral whose rotation advances with bass energy + a kick on every beat;
        // motionless when silent (rot only grows from audio).
        (
            "04-spiral-beat",
            vec![
                fade(),
                scope(
                    "d=i*0.92+v*0.15; r=rot+i*12.566; x=cos(r)*d; y=sin(r)*d",
                    "vol=getspec(0.05,0,2); rot=rot+vol*0.40",
                    "rot=rot+0.25",
                    "n=360; rot=0",
                    &[0x00FF_A000, 0x00FF_2060],
                    2,
                    true,
                ),
            ],
        ),
        // A waveform ring sucked into a swirl whose speed tracks the bass.
        (
            "05-vortex",
            vec![
                fade(),
                scope(
                    "r=i*6.283; d=0.55+v*0.35; x=cos(r)*d; y=sin(r)*d",
                    "",
                    "",
                    "n=256",
                    &[0x0060_FFC0, 0x0020_80FF],
                    2,
                    true,
                ),
                dmove(
                    "r=r+sw; d=d*0.98",
                    "sw=0.02+getspec(0.10,0,2)*0.25",
                    "sw=0.02",
                    false,
                ),
            ],
        ),
        // A spectrum ring zoomed outward into a rotating tunnel (the lively one).
        (
            "06-tunnel",
            vec![
                fade(),
                scope(
                    "r=i*6.283; d=0.70+v*0.25; x=cos(r)*d; y=sin(r)*d",
                    "",
                    "",
                    "n=200",
                    &[0x00FF_FFFF, 0x0080_40FF],
                    6,
                    true,
                ),
                dmove("d=d*1.04; r=r+0.015", "", "", true),
            ],
        ),
    ];
    // The engine's startup render mode is Replace (as in the original), so
    // every bundled preset requests its additive glow explicitly.
    for (_, comps) in &mut all {
        comps.insert(0, additive_render_mode());
    }
    all
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{builder::write_preset, preset};

    #[test]
    fn all_presets_round_trip_and_have_effects() {
        for (name, spec) in presets() {
            let bytes = write_preset(&spec);
            let list = preset::parse(&bytes)
                .unwrap_or_else(|e| panic!("preset {name} failed to parse: {e}"));
            assert_eq!(
                list.effects.len(),
                spec.len(),
                "preset {name}: every component should survive the round-trip",
            );
        }
    }
}
