//! `.avs` binary preset loader.
//!
//! Format (Nullsoft AVS 0.2): the 24-byte signature, then the **root effect
//! list**'s saved config — a 1-byte `mode` (optionally extended when bit `0x80`
//! is set), optional extended-APE fields, then its child components written
//! back-to-back. Each component is `i32 id`, then — if `id >= DLLRENDERBASE` —
//! a 32-byte APE id string, then `i32 size` and `size` bytes of config.
//!
//! Builtin ids `0..=45` map to effects (the `initfx()` registration order from
//! `rlib.cpp`). The nestable **Effect List** is the built-in APE
//! `"AVS 2.8+ Effect List APE"`, whose config is itself a render-list (recursion).
//! Unknown/unsupported components are skipped (their `size` bytes consumed).
//!
//! Config byte-layouts are ported from each `r_*.cpp`'s `load_config`. Confirmed
//! so far: Superscope, Dynamic Movement, Movement. Effects whose layout isn't
//! ported yet are built with defaults (config ignored) rather than misparsed.

use std::path::Path;

use crate::blend::Blend;
use crate::effect::{Effect, EffectList};
use crate::effects::{
    Avi, BassSpin, BlitterFB, Blur, Brightness, BufferSave, Bump, ChannelShift, ClearScreen,
    ColorClip,
    ColorFade, ColorModifier, ColorReduction, Comment, CustomBpm, DotFountain, DotGrid, DotPlane,
    DynamicDistanceModifier, DynamicMovement, DynamicShift, FadeOut, FastBright, Grain,
    Interferences, Interleave, Invert, Mirror, Mosaic, Movement, MovingParticle, Multiplier, Nop,
    OneTone, OscRing, OscStar, Picture, RotatingStars, RotoBlitter, Scatter, SetRenderMode,
    SimpleSpectrum, Starfield, Superscope, Text, Timescope, Water,
};
use crate::font;
use crate::framebuffer::rgb;

/// The 0.2 preset signature (`"Nullsoft AVS Preset 0.2"` + `0x1A`). What the
/// writer emits.
pub const SIGNATURE: &[u8] = b"Nullsoft AVS Preset 0.2\x1a";

/// The older 0.1 signature. The component framing (`id`, `size`, config) is the
/// same as 0.2, so the reader accepts both — many classic real-world presets
/// (e.g. the Winamp/visbot preset packs) are 0.1.
pub const SIGNATURE_01: &[u8] = b"Nullsoft AVS Preset 0.1\x1a";

/// Component ids at or above this are APE (DLL / built-in-APE) effects, with a
/// 32-byte id string following the id.
const DLLRENDERBASE: i32 = 16384;

/// The built-in APE id for the nestable Effect List.
const LIST_APE_ID: &str = "AVS 2.8+ Effect List APE";

/// Movement's "custom EEL" effect index.
const TRANS_CUSTOM: i32 = 32767;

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
    fn u8(&mut self) -> Option<u8> {
        let v = self.b.get(self.pos).copied();
        if v.is_some() {
            self.pos += 1;
        }
        v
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
    /// AVS `load_string`: a 4-byte length then that many bytes (NUL-terminated).
    fn string(&mut self) -> String {
        let len = self.i32().unwrap_or(0).max(0) as usize;
        let bytes = self.take(len).unwrap_or(&[]);
        cstr(bytes)
    }
}

/// Bytes up to the first NUL, lossy UTF-8.
fn cstr(bytes: &[u8]) -> String {
    let end = bytes.iter().position(|&b| b == 0).unwrap_or(bytes.len());
    String::from_utf8_lossy(&bytes[..end]).into_owned()
}

/// Convert an AVS/Win32 colour (`0x00BBGGRR`) to our `0x00RRGGBB`.
fn avs_color(c: i32) -> u32 {
    let c = c as u32;
    rgb(
        (c & 0xff) as u8,
        ((c >> 8) & 0xff) as u8,
        ((c >> 16) & 0xff) as u8,
    )
}

/// Load + parse a `.avs` file into a runnable effect list. Asset-loading
/// components (Picture) resolve file names against the preset's directory.
pub fn load_file(path: &Path) -> Result<EffectList, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
    parse_in_dir(&bytes, path.parent())
}

/// Parse `.avs` bytes into the root effect list (no asset directory —
/// Picture components load nothing).
pub fn parse(bytes: &[u8]) -> Result<EffectList, String> {
    parse_in_dir(bytes, None)
}

/// [`parse`], with a base directory for components that reference files.
pub fn parse_in_dir(bytes: &[u8], dir: Option<&Path>) -> Result<EffectList, String> {
    let body = if let Some(b) = bytes.strip_prefix(SIGNATURE) {
        b
    } else if let Some(b) = bytes.strip_prefix(SIGNATURE_01) {
        b
    } else {
        return Err("not a Nullsoft AVS preset (bad signature)".into());
    };

    // The root is a render list: a mode byte (+ optional extension) then children.
    let mut r = Reader::new(body);
    read_list_header(&mut r);
    let list = parse_children(&mut r, dir);
    if !list.effects.is_empty() {
        return Ok(list);
    }
    // Fallback: a few writers omit the root header — retry as a bare child stream.
    let mut r2 = Reader::new(body);
    let list2 = parse_children(&mut r2, dir);
    if list2.effects.is_empty() {
        return Err("no supported components in preset".into());
    }
    Ok(list2)
}

/// Read an effect list's header (mode byte, optional `0x80`-extended mode).
fn read_list_header(r: &mut Reader) {
    let Some(mode) = r.u8() else { return };
    if mode & 0x80 != 0 {
        // extended mode: a following i32 is OR'd into mode (we don't use it yet)
        r.i32();
    }
    // Extended-APE list fields (inblend/outblend/buffers/invert/beat) only exist
    // when `get_extended_datasize() > 0`, which builtin lists don't set — skip.
}

/// Read components until the buffer is exhausted, into an effect list.
fn parse_children(r: &mut Reader, dir: Option<&Path>) -> EffectList {
    let mut list = EffectList::new();
    while r.remaining() >= 8 {
        let Some(id) = r.i32() else { break };
        let ape_id = if id >= DLLRENDERBASE {
            match r.take(32) {
                Some(s) => Some(cstr(s)),
                None => break,
            }
        } else {
            None
        };
        let Some(size) = r.i32() else { break };
        if size < 0 {
            break;
        }
        let Some(cfg) = r.take(size as usize) else {
            break;
        };

        if let Some(ape) = ape_id {
            if ape == LIST_APE_ID {
                // Nested Effect List: its config is itself a render list.
                let mut nr = Reader::new(cfg);
                read_list_header(&mut nr);
                let child = parse_children(&mut nr, dir);
                list.push(Box::new(child));
            } else if let Some(effect) = build_ape(&ape, cfg) {
                list.push(effect);
            }
            // else: unknown APE — skipped.
        } else if let Some(effect) = build_builtin(id, cfg, dir) {
            list.push(effect);
        }
    }
    list
}

/// Map a builtin component id (`initfx` order) + its config to an effect.
/// Returns `None` for ids not yet supported (the caller skips them).
fn build_builtin(id: i32, cfg: &[u8], dir: Option<&Path>) -> Option<Box<dyn Effect>> {
    match id {
        0 => Some(Box::new(SimpleSpectrum)),
        1 => Some(Box::new(DotPlane::default())),
        2 => Some(Box::new(OscStar::default())),
        3 => Some(Box::new(parse_fadeout(cfg))),
        4 => Some(Box::new(BlitterFB::from_config(cfg))),
        5 => Some(Box::new(ClearScreen::new(0, false, true))), // NF Clear (on-beat)
        6 => Some(Box::new(Blur::from_config(cfg))),
        7 => Some(Box::new(BassSpin::default())),
        8 => Some(Box::new(MovingParticle::default())),
        9 => Some(Box::new(RotoBlitter::from_config(cfg))),
        10 => Some(Box::new(Nop("SVP"))),
        11 => Some(Box::new(ColorFade)),
        12 => Some(Box::new(ColorClip::default())),
        13 => Some(Box::new(RotatingStars::default())),
        14 => Some(Box::new(OscRing)),
        15 => Some(parse_movement(cfg)),
        16 => Some(Box::new(Scatter::default())),
        17 => Some(Box::new(DotGrid::default())),
        18 => Some(Box::new(BufferSave::from_config(cfg))),
        19 => Some(Box::new(DotFountain::default())),
        20 => Some(Box::new(Water::default())),
        21 => Some(Box::new(Comment)),
        22 => Some(Box::new(Brightness::uniform(1.0))),
        23 => Some(Box::new(Interleave::default())),
        24 => Some(Box::new(Grain::default())),
        25 => Some(Box::new(ClearScreen::new(0, true, false))),
        26 => Some(Box::new(Mirror)),
        27 => Some(Box::new(Starfield::default())),
        28 => Some(Box::new(parse_text(cfg))),
        29 => Some(Box::new(Bump::default())),
        30 => Some(Box::new(Mosaic::default())),
        31 => Some(Box::new(Water::default())),
        32 => Some(Box::new(Avi::from_config(cfg, dir))),
        33 => Some(Box::new(CustomBpm::from_config(cfg))),
        34 => Some(Box::new(Picture::from_config(cfg, dir))),
        35 => Some(Box::new(parse_ddm(cfg))),
        36 => parse_superscope(cfg).map(|s| Box::new(s) as Box<dyn Effect>),
        37 => Some(Box::new(Invert)),
        38 => Some(Box::new(OneTone::default())),
        39 => Some(Box::new(Timescope::default())),
        40 => Some(Box::new(parse_set_render_mode(cfg))),
        41 => Some(Box::new(Interferences::default())),
        42 => parse_dshift(cfg).map(|d| Box::new(d) as Box<dyn Effect>),
        43 => parse_dmove(cfg).map(|d| Box::new(d) as Box<dyn Effect>),
        44 => Some(Box::new(FastBright::default())),
        45 => parse_dcolormod(cfg).map(|c| Box::new(c) as Box<dyn Effect>),
        _ => None,
    }
}

/// Map a built-in APE (matched by its id string) + config to an effect.
fn build_ape(ape: &str, cfg: &[u8]) -> Option<Box<dyn Effect>> {
    let lower = ape.to_ascii_lowercase();
    let lead = || -> Option<u8> { Some(i32::from_le_bytes(cfg.get(0..4)?.try_into().ok()?) as u8) };
    if lower.contains("channel shift") {
        Some(Box::new(ChannelShift {
            mode: lead().unwrap_or(3),
        }))
    } else if lower.contains("multiplier") {
        Some(Box::new(Multiplier {
            mode: lead().unwrap_or(2),
        }))
    } else if lower.contains("color reduction") {
        Some(Box::new(ColorReduction {
            bits: lead().map(|b| b.clamp(1, 8)).unwrap_or(4),
        }))
    } else {
        None
    }
}

/// Fadeout (`r_fadeout`) config: `fadelen` then the target colour.
fn parse_fadeout(cfg: &[u8]) -> FadeOut {
    let mut r = Reader::new(cfg);
    let amount = r.i32().unwrap_or(16).clamp(0, 255) as u8;
    let target = r.i32().map(avs_color).unwrap_or(0);
    FadeOut { amount, target }
}

fn parse_dshift(cfg: &[u8]) -> Option<DynamicShift> {
    let mut r = Reader::new(cfg);
    let [_point, frame, beat, init] = read_four_strings(&mut r);
    DynamicShift::from_config(&frame, &init, &beat, false).ok()
}

/// Read the 4 EEL code blocks shared by Superscope / Dynamic Movement
/// (`point, frame, beat, init`).
///
/// Three layouts: AVS 0.2 length-prefixed (a `1` flag then 4 length-prefixed
/// strings), AVS 0.2 legacy (a `0` flag then 4×256-byte blocks), and AVS 0.1
/// (**no** flag byte — the 4×256-byte blocks start immediately). EEL code never
/// begins with `0x00`/`0x01`, so the leading byte disambiguates: `1` = prefixed,
/// `0` = consume the 0.2 legacy flag, anything else = 0.1 (code starts here).
fn read_four_strings(r: &mut Reader) -> [String; 4] {
    let lead = r.b.get(r.pos).copied().unwrap_or(0);
    if lead == 1 {
        r.pos += 1; // 0.2 length-prefixed flag
        return [r.string(), r.string(), r.string(), r.string()];
    }
    if lead == 0 {
        r.pos += 1; // 0.2 legacy flag (0.1 has no flag byte)
    }
    if let Some(block) = r.take(1024) {
        [
            cstr(&block[0..256]),
            cstr(&block[256..512]),
            cstr(&block[512..768]),
            cstr(&block[768..1024]),
        ]
    } else {
        [String::new(), String::new(), String::new(), String::new()]
    }
}

fn parse_superscope(cfg: &[u8]) -> Option<Superscope> {
    let mut r = Reader::new(cfg);
    let [point, frame, beat, init] = read_four_strings(&mut r);
    let which_ch = r.i32().unwrap_or(2);
    let num_colors = r.i32().unwrap_or(0).clamp(0, 16) as usize;
    let mut colors = Vec::with_capacity(num_colors);
    for _ in 0..num_colors {
        match r.i32() {
            Some(c) => colors.push(avs_color(c)),
            None => break,
        }
    }
    let mode = r.i32().unwrap_or(0);
    Superscope::from_config(&point, &frame, &beat, &init, colors, which_ch, mode).ok()
}

/// Text config (`r_text` `load_config`): 11 ints, a 60-byte `CHOOSEFONT` and
/// 60-byte `LOGFONT` (only the font height survives the port — glyphs come
/// from the built-in bitmap font), a length-prefixed text blob, then 7 more
/// ints. Text colours are stored in framebuffer order (the original swaps
/// them only when handing them to GDI), so no BGR conversion here.
fn parse_text(cfg: &[u8]) -> Text {
    let mut r = Reader::new(cfg);
    let mut next = |d: i32| r.i32().unwrap_or(d);
    let enabled = next(1) != 0;
    let color = next(0xFF_FFFF) as u32 & 0x00FF_FFFF;
    let blend = next(0) != 0;
    let blendavg = next(0) != 0;
    let onbeat = next(0) != 0;
    let insert_blank = next(0) != 0;
    let random_pos = next(0) != 0;
    let valign = next(4);
    let halign = next(1);
    let onbeat_speed = next(15);
    let norm_speed = next(15);
    let _choosefont = r.take(60);
    // LOGFONT: lfHeight is the first i32; the face name can't be honoured.
    let lf_height = if r.remaining() >= 60 {
        let lf = r.take(60).expect("checked length");
        i32::from_le_bytes(lf[0..4].try_into().expect("4 bytes"))
    } else {
        0
    };
    let scale = ((lf_height.unsigned_abs() as usize + 4) / font::GLYPH_H).max(1);
    let text = r.string();
    let mut next = |d: i32| r.i32().unwrap_or(d);
    let outline = next(0) != 0;
    let outline_color = next(0) as u32 & 0x00FF_FFFF;
    let xshift = next(0);
    let yshift = next(0);
    let outline_size = next(1);
    let random_word = next(0) != 0;
    let shadow = next(0) != 0;
    Text {
        enabled,
        color,
        blend,
        blendavg,
        onbeat,
        insert_blank,
        random_pos,
        valign,
        halign,
        onbeat_speed,
        norm_speed,
        text,
        outline,
        outline_color,
        xshift,
        yshift,
        outline_size,
        random_word,
        shadow,
        scale,
        ..Text::default()
    }
    .init_placement()
}

/// Dynamic Distance Modifier config: the 4 code blocks then blend + subpixel.
fn parse_ddm(cfg: &[u8]) -> DynamicDistanceModifier {
    let mut r = Reader::new(cfg);
    let [point, frame, beat, init] = read_four_strings(&mut r);
    let blend = r.i32().unwrap_or(0) != 0;
    let subpixel = r.i32().unwrap_or(0) != 0;
    DynamicDistanceModifier::from_config(&point, &frame, &beat, &init, blend, subpixel)
}

fn parse_dmove(cfg: &[u8]) -> Option<DynamicMovement> {
    let mut r = Reader::new(cfg);
    let [point, frame, beat, init] = read_four_strings(&mut r);
    let subpixel = r.i32().unwrap_or(0) != 0;
    let rect = r.i32().unwrap_or(0) != 0;
    let xres = r.i32().unwrap_or(16).max(2) as usize;
    let yres = r.i32().unwrap_or(16).max(2) as usize;
    let blend = r.i32().unwrap_or(0) != 0;
    let wrap = r.i32().unwrap_or(0) != 0;
    let _buffern = r.i32().unwrap_or(0);
    let nomove = r.i32().unwrap_or(0) != 0;
    DynamicMovement::from_config(
        &point, &frame, &beat, &init, subpixel, rect, xres, yres, blend, wrap, nomove,
    )
    .ok()
}

/// Set Render Mode config: a single i32 whose low byte is the AVS blend index.
/// Set Render Mode packs everything into one word: bit 31 = enabled, low byte
/// = blend mode, byte 1 = adjustable-blend alpha, byte 2 = line width.
fn parse_set_render_mode(cfg: &[u8]) -> SetRenderMode {
    let mut r = Reader::new(cfg);
    // Original constructor default: enabled, replace, line width 1.
    let mode = r.i32().unwrap_or(0x80010000u32 as i32) as u32;
    let alpha = ((mode >> 8) & 0xff) as u8;
    let blend = match mode & 0xff {
        1 => Blend::Additive,
        2 => Blend::Maximum,
        3 => Blend::FiftyFifty,
        4 => Blend::Sub1,
        5 => Blend::Sub2,
        6 => Blend::Multiply,
        // BLEND_ADJ(*fb, color, v) weights the *destination* by v, so it maps
        // to our source-weighted Adjustable(255 - v).
        7 => Blend::Adjustable(255 - alpha),
        8 => Blend::Xor,
        9 => Blend::Minimum,
        _ => Blend::Replace, // 0 and anything unknown (BLEND_LINE's default arm)
    };
    SetRenderMode {
        enabled: mode & 0x8000_0000 != 0,
        blend,
        line_width: ((mode >> 16) & 0xff) as u8,
    }
}

fn parse_dcolormod(cfg: &[u8]) -> Option<ColorModifier> {
    let mut r = Reader::new(cfg);
    let [level, frame, beat, init] = read_four_strings(&mut r);
    let recompute = r.i32().unwrap_or(1) != 0;
    ColorModifier::from_config(&level, &frame, &beat, &init, recompute).ok()
}

fn parse_movement(cfg: &[u8]) -> Box<dyn Effect> {
    let mut r = Reader::new(cfg);
    let effect = r.i32().unwrap_or(0);
    if effect == TRANS_CUSTOM {
        // Optional "!rect " prefix forces rectangular coords.
        let mut rect_prefix = false;
        if r.b[r.pos..].starts_with(b"!rect ") {
            r.pos += 6;
            rect_prefix = true;
        }
        // Same flag disambiguation as `read_four_strings`: `1` = length-prefixed
        // (0.2), `0` = consume the 0.2 legacy flag, anything else = 0.1 (the EEL
        // code starts immediately, with no flag byte).
        let lead = r.b.get(r.pos).copied().unwrap_or(0);
        let code = if lead == 1 {
            r.pos += 1;
            r.string()
        } else {
            if lead == 0 {
                r.pos += 1;
            }
            // up to 256 bytes, NUL-terminated
            let take = r.remaining().min(256);
            cstr(r.take(take).unwrap_or(&[]))
        };
        let blend = r.i32().unwrap_or(0) != 0;
        let sourcemapped = r.i32().unwrap_or(0);
        let rectangular = r.i32().unwrap_or(0) != 0;
        let subpixel = r.i32().unwrap_or(0) != 0;
        let wrap = r.i32().unwrap_or(0) != 0;
        Box::new(Movement::custom(
            &code,
            rect_prefix || rectangular,
            wrap,
            subpixel,
            blend,
            sourcemapped,
        ))
    } else {
        // Built-in Movement preset: a fixed formula selected by `effect` index.
        // The same trailing flags follow the index (`rectangular` is ignored —
        // each built-in fixes its own coordinate mode).
        let blend = r.i32().unwrap_or(0) != 0;
        let sourcemapped = r.i32().unwrap_or(0);
        let _rectangular = r.i32().unwrap_or(0);
        let subpixel = r.i32().unwrap_or(0) != 0;
        let wrap = r.i32().unwrap_or(0) != 0;
        Box::new(Movement::builtin(
            effect,
            blend,
            subpixel,
            wrap,
            sourcemapped,
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ss_cfg(point: &str) -> Vec<u8> {
        // flag=1, then 4 length-prefixed strings, which_ch, num_colors=1, 1 color, mode
        let mut v = vec![1u8];
        for s in [point, "", "", ""] {
            let b = s.as_bytes();
            v.extend_from_slice(&((b.len() as i32 + 1).to_le_bytes()));
            v.extend_from_slice(b);
            v.push(0);
        }
        v.extend_from_slice(&2i32.to_le_bytes()); // which_ch
        v.extend_from_slice(&1i32.to_le_bytes()); // num_colors
        v.extend_from_slice(&0x00FF_FFFFi32.to_le_bytes()); // color
        v.extend_from_slice(&1i32.to_le_bytes()); // mode
        v
    }

    fn preset_with(id: i32, cfg: &[u8]) -> Vec<u8> {
        let mut v = SIGNATURE.to_vec();
        v.push(0); // root list mode byte
        v.extend_from_slice(&id.to_le_bytes());
        v.extend_from_slice(&(cfg.len() as i32).to_le_bytes());
        v.extend_from_slice(cfg);
        v
    }

    #[test]
    fn rejects_bad_signature() {
        assert!(parse(b"not avs").is_err());
    }

    #[test]
    fn set_render_mode_unpacks_the_word() {
        // enabled | width 3 | alpha 0x40 | mode 7 (adjustable).
        let m = parse_set_render_mode(&(0x8003_4007u32 as i32).to_le_bytes());
        assert!(m.enabled);
        assert_eq!(m.line_width, 3);
        assert_eq!(m.blend, Blend::Adjustable(255 - 0x40));

        // Disabled: bit 31 clear — the effect must leave the global alone.
        let m = parse_set_render_mode(&0x0001_0001i32.to_le_bytes());
        assert!(!m.enabled);

        // Unknown mode falls back to Replace (BLEND_LINE's default arm).
        let m = parse_set_render_mode(&(0x8001_0063u32 as i32).to_le_bytes());
        assert_eq!(m.blend, Blend::Replace);
        // Mode 9 is minimum.
        let m = parse_set_render_mode(&(0x8001_0009u32 as i32).to_le_bytes());
        assert_eq!(m.blend, Blend::Minimum);

        // Empty config = original constructor default: enabled, replace, lw 1.
        let m = parse_set_render_mode(&[]);
        assert!(m.enabled);
        assert_eq!(m.blend, Blend::Replace);
        assert_eq!(m.line_width, 1);
    }

    #[test]
    fn disabled_render_mode_leaves_global_untouched() {
        use crate::effect::Frame;
        let data = vis_api::VisData::default();
        let f = Frame {
            data: &data,
            is_beat: false,
            frame: 0,
            time: 0.0,
        };
        let mut fb = crate::framebuffer::Framebuffer::new(4, 4);
        fb.blend_mode = Blend::Additive;
        fb.line_width = 7;
        let mut m = parse_set_render_mode(&0x0001_0003i32.to_le_bytes());
        m.render(&f, &mut fb);
        assert_eq!(fb.blend_mode, Blend::Additive);
        assert_eq!(fb.line_width, 7);
        let mut m = parse_set_render_mode(&(0x8000_0003u32 as i32).to_le_bytes());
        m.render(&f, &mut fb);
        assert_eq!(fb.blend_mode, Blend::FiftyFifty);
        assert_eq!(fb.line_width, 0);
    }

    #[test]
    fn parses_superscope_component() {
        let cfg = ss_cfg("x=i*2-1; y=v");
        let bytes = preset_with(36, &cfg);
        let list = parse(&bytes).expect("parse");
        assert_eq!(list.effects.len(), 1);
        assert_eq!(list.effects[0].name(), "Superscope");
    }

    #[test]
    fn skips_unknown_keeps_known() {
        // unknown id 999 then a superscope
        let cfg = ss_cfg("x=0; y=0");
        let mut v = SIGNATURE.to_vec();
        v.push(0);
        v.extend_from_slice(&999i32.to_le_bytes());
        v.extend_from_slice(&4i32.to_le_bytes());
        v.extend_from_slice(&[0, 0, 0, 0]);
        v.extend_from_slice(&36i32.to_le_bytes());
        v.extend_from_slice(&(cfg.len() as i32).to_le_bytes());
        v.extend_from_slice(&cfg);
        let list = parse(&v).expect("parse");
        assert_eq!(list.effects.len(), 1, "unknown skipped, superscope kept");
    }

    #[test]
    fn parsed_superscope_renders() {
        let cfg = ss_cfg("d=i*2-1; x=d; y=v; red=1; green=1; blue=1; drawmode=1");
        let list = parse(&preset_with(36, &cfg)).expect("parse");
        let mut e = crate::AvsEngine::new(128, 96);
        e.set_preset(list);
        let mut d = vis_api::VisData::default();
        for (i, s) in d.waveform[0].iter_mut().enumerate() {
            *s = (128.0 + (i as f64 * 0.3).sin() * 90.0) as u8;
        }
        d.waveform[1] = d.waveform[0];
        for _ in 0..5 {
            e.render(&d, 1.0 / 30.0);
        }
        let lit = e.fb.current.iter().filter(|&&p| p != 0).count();
        assert!(lit > 0, "parsed superscope should draw");
    }

    #[test]
    fn nested_effect_list_recurses() {
        let cfg = ss_cfg("x=0;y=0");
        // inner list config: mode byte + one superscope component
        let mut inner = vec![0u8];
        inner.extend_from_slice(&36i32.to_le_bytes());
        inner.extend_from_slice(&(cfg.len() as i32).to_le_bytes());
        inner.extend_from_slice(&cfg);
        // outer component: APE id (>=DLLRENDERBASE) + 32-byte LIST id + size + inner
        let mut v = SIGNATURE.to_vec();
        v.push(0);
        v.extend_from_slice(&DLLRENDERBASE.to_le_bytes());
        let mut ape = [0u8; 32];
        ape[..LIST_APE_ID.len()].copy_from_slice(LIST_APE_ID.as_bytes());
        v.extend_from_slice(&ape);
        v.extend_from_slice(&(inner.len() as i32).to_le_bytes());
        v.extend_from_slice(&inner);
        let list = parse(&v).expect("parse");
        assert_eq!(list.effects.len(), 1);
        assert_eq!(list.effects[0].name(), "Effect List");
    }
}
