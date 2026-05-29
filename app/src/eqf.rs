//! Winamp `.EQF` equalizer-preset files (read/write a single preset).
//!
//! Layout of a v1.1 single-preset export:
//! - 31-byte magic header `"Winamp EQ library file v1.1\x1a!--"`
//! - 257-byte NUL-padded preset name
//! - 11 bytes: 10 band values then the preamp, each `0..=63`
//!
//! Each byte is an inverted slider position: `0` = top (+[`GAIN_RANGE`] dB),
//! `~31.5` = centre (0 dB), `63` = bottom (−[`GAIN_RANGE`] dB).

use crate::eq_window::GAIN_RANGE;

const MAGIC: &[u8] = b"Winamp EQ library file v1.1\x1a!--";
const NAME_LEN: usize = 257;
const BAND_BYTES: usize = 11; // 10 bands + preamp
const MIN_LEN: usize = 31 + NAME_LEN + BAND_BYTES;

/// One equalizer preset: a name, preamp, and 10 band gains (dB).
#[derive(Debug, Clone, PartialEq)]
pub struct Preset {
    pub name: String,
    pub preamp_db: f32,
    pub gains_db: [f32; 10],
}

/// Serialize a preset to `.EQF` bytes.
pub fn write(p: &Preset) -> Vec<u8> {
    let mut buf = Vec::with_capacity(MIN_LEN);
    buf.extend_from_slice(MAGIC);
    let mut name = [0u8; NAME_LEN];
    for (slot, b) in name.iter_mut().zip(p.name.bytes().take(NAME_LEN - 1)) {
        *slot = b;
    }
    buf.extend_from_slice(&name);
    for &g in &p.gains_db {
        buf.push(db_to_val(g));
    }
    buf.push(db_to_val(p.preamp_db));
    buf
}

/// Parse a preset from `.EQF` bytes, or `None` if it isn't a valid v1.1 file.
pub fn read(bytes: &[u8]) -> Option<Preset> {
    if bytes.len() < MIN_LEN || bytes[..27] != MAGIC[..27] {
        return None;
    }
    let name_buf = &bytes[31..31 + NAME_LEN];
    let end = name_buf.iter().position(|&b| b == 0).unwrap_or(NAME_LEN);
    let name = String::from_utf8_lossy(&name_buf[..end]).into_owned();
    let vals = &bytes[31 + NAME_LEN..31 + NAME_LEN + BAND_BYTES];
    let mut gains_db = [0.0f32; 10];
    for (g, &v) in gains_db.iter_mut().zip(&vals[..10]) {
        *g = val_to_db(v);
    }
    Some(Preset {
        name,
        gains_db,
        preamp_db: val_to_db(vals[10]),
    })
}

/// Map a dB gain to a `0..=63` slider byte (inverted: 0 = top boost).
fn db_to_val(db: f32) -> u8 {
    let v = 31.5 * (1.0 - db / GAIN_RANGE);
    v.round().clamp(0.0, 63.0) as u8
}

/// Map a `0..=63` slider byte back to a dB gain.
fn val_to_db(v: u8) -> f32 {
    (31.5 - v as f32) / 31.5 * GAIN_RANGE
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_preserves_within_quantization() {
        let p = Preset {
            name: "My Preset".into(),
            preamp_db: 6.0,
            gains_db: [12.0, 9.0, 4.0, 0.0, -4.0, -8.0, -4.0, 2.0, 7.0, -12.0],
        };
        let bytes = write(&p);
        assert_eq!(bytes.len(), MIN_LEN);
        let back = read(&bytes).expect("valid eqf");
        assert_eq!(back.name, "My Preset");
        // Quantized to 64 steps over ±12 dB ⇒ < ~0.4 dB error per band.
        assert!((back.preamp_db - p.preamp_db).abs() < 0.4);
        for (a, b) in back.gains_db.iter().zip(&p.gains_db) {
            assert!((a - b).abs() < 0.4, "{a} vs {b}");
        }
    }

    #[test]
    fn flat_preset_is_centred() {
        // 0 dB everywhere maps near the centre byte (31 or 32).
        let bytes = write(&Preset {
            name: "Flat".into(),
            preamp_db: 0.0,
            gains_db: [0.0; 10],
        });
        let vals = &bytes[31 + NAME_LEN..];
        assert!(vals.iter().all(|&v| v == 31 || v == 32), "got {vals:?}");
    }

    #[test]
    fn rejects_garbage() {
        assert!(read(b"not an eqf file").is_none());
        assert!(read(&[]).is_none());
    }
}
