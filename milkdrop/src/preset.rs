//! `.milk` preset parsing. The format is INI-ish: an optional `[preset00]`
//! section header, `key=value` scalar lines, and numbered equation lines
//! (`per_frame_init_1=`, `per_frame_1=`, `per_pixel_1=`, …) that concatenate
//! into the three EEL code blocks. Custom waves/shapes come as
//! `wavecode_I_*`/`shapecode_I_*` scalar blocks plus `wave_I_init1=` /
//! `wave_I_per_frame1=` / `wave_I_per_point1=` (and `shape_I_init1=` /
//! `shape_I_per_frame1=`) code lines — note there's **no** underscore before
//! those trailing line numbers, unlike the main blocks. MilkDrop 2 shader
//! blocks (`warp_1=`, `comp_1=`) are ignored.

use std::collections::HashMap;

/// Slots per preset (MilkDrop's `MAX_CUSTOM_WAVES`/`MAX_CUSTOM_SHAPES`).
pub const MAX_CUSTOM: usize = 4;

/// One `wavecode_I_*` custom-wave block. Defaults match `CState::Default`.
#[derive(Debug, Clone)]
pub struct WaveCode {
    pub enabled: bool,
    pub samples: i32,
    pub sep: i32,
    pub scaling: f64,
    pub smoothing: f64,
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
    pub spectrum: bool,
    pub use_dots: bool,
    pub draw_thick: bool,
    pub additive: bool,
    pub init: String,
    pub per_frame: String,
    pub per_point: String,
}

impl Default for WaveCode {
    fn default() -> Self {
        Self {
            enabled: false,
            samples: 512,
            sep: 0,
            scaling: 1.0,
            smoothing: 0.5,
            r: 1.0,
            g: 1.0,
            b: 1.0,
            a: 1.0,
            spectrum: false,
            use_dots: false,
            draw_thick: false,
            additive: false,
            init: String::new(),
            per_frame: String::new(),
            per_point: String::new(),
        }
    }
}

/// One `shapecode_I_*` custom-shape block. Defaults match `CState::Default`.
#[derive(Debug, Clone)]
pub struct ShapeCode {
    pub enabled: bool,
    pub sides: i32,
    pub additive: bool,
    pub thick_outline: bool,
    pub textured: bool,
    pub instances: i32,
    pub x: f64,
    pub y: f64,
    pub rad: f64,
    pub ang: f64,
    pub tex_ang: f64,
    pub tex_zoom: f64,
    pub r: f64,
    pub g: f64,
    pub b: f64,
    pub a: f64,
    pub r2: f64,
    pub g2: f64,
    pub b2: f64,
    pub a2: f64,
    pub border_r: f64,
    pub border_g: f64,
    pub border_b: f64,
    pub border_a: f64,
    pub init: String,
    pub per_frame: String,
}

impl Default for ShapeCode {
    fn default() -> Self {
        Self {
            enabled: false,
            sides: 4,
            additive: false,
            thick_outline: false,
            textured: false,
            instances: 1,
            x: 0.5,
            y: 0.5,
            rad: 0.1,
            ang: 0.0,
            tex_ang: 0.0,
            tex_zoom: 1.0,
            r: 1.0,
            g: 0.0,
            b: 0.0,
            a: 1.0,
            r2: 0.0,
            g2: 1.0,
            b2: 0.0,
            a2: 0.0,
            border_r: 1.0,
            border_g: 1.0,
            border_b: 1.0,
            border_a: 0.1,
            init: String::new(),
            per_frame: String::new(),
        }
    }
}

/// A parsed `.milk` preset: scalar defaults plus the three code blocks.
#[derive(Debug, Clone, Default)]
pub struct MilkPreset {
    /// Scalar `key=value` lines, keys lowercased (`fdecay`, `zoom`, …).
    pub scalars: HashMap<String, f64>,
    /// `per_frame_init_N=` lines, joined in numeric order.
    pub per_frame_init: String,
    /// `per_frame_N=` lines, joined in numeric order.
    pub per_frame: String,
    /// `per_pixel_N=` lines, joined in numeric order.
    pub per_pixel: String,
    /// Custom waves 0..3.
    pub waves: [WaveCode; MAX_CUSTOM],
    /// Custom shapes 0..3.
    pub shapes: [ShapeCode; MAX_CUSTOM],
    /// MilkDrop 2 `warp_N=` HLSL block (empty for MD1 presets).
    pub warp_shader: String,
    /// MilkDrop 2 `comp_N=` HLSL block (empty for MD1 presets).
    pub comp_shader: String,
}

impl MilkPreset {
    /// Scalar by (lowercase) key, or `default` when the preset omits it.
    pub fn get(&self, key: &str, default: f64) -> f64 {
        self.scalars.get(key).copied().unwrap_or(default)
    }

    /// The pixel-shader model the warp/comp shaders were written for:
    /// `(warp, comp)`, 0 = fixed-function (MD1). The original's
    /// version-keyed reading of `PSVERSION` / `PSVERSION_WARP/_COMP`.
    pub fn ps_versions(&self) -> (i32, i32) {
        let file_version = self.get("milkdrop_preset_version", 100.0) as i32;
        if file_version < 200 {
            (0, 0)
        } else if file_version == 200 {
            let v = self.get("psversion", 2.0) as i32;
            (v, v)
        } else {
            (
                self.get("psversion_warp", 2.0) as i32,
                self.get("psversion_comp", 2.0) as i32,
            )
        }
    }
}

/// Split `per_frame_12` into (`per_frame`, 12). Returns `None` when the key
/// has no numeric suffix.
fn split_numbered(key: &str) -> Option<(&str, u32)> {
    let (prefix, num) = key.rsplit_once('_')?;
    Some((prefix, num.parse().ok()?))
}

/// Split a trailing line number off a custom-code key tail (`init7` →
/// (`init`, 7)). These have no underscore before the number.
fn split_trailing_num(tail: &str) -> Option<(&str, u32)> {
    let digits = tail.len() - tail.bytes().rev().take_while(u8::is_ascii_digit).count();
    let (name, num) = tail.split_at(digits);
    Some((name, num.parse().ok()?))
}

/// Parse `wave_0_init7` / `shape_2_per_frame3` style keys into
/// (slot, block name, line number). `kind` is `"wave"` or `"shape"`.
fn custom_code_key<'a>(key: &'a str, kind: &str) -> Option<(usize, &'a str, u32)> {
    let rest = key.strip_prefix(kind)?.strip_prefix('_')?;
    let (idx, tail) = rest.split_once('_')?;
    let i = idx.parse::<usize>().ok()?;
    let (block, n) = split_trailing_num(tail)?;
    matches!(block, "init" | "per_frame" | "per_point").then_some((i, block, n))
}

/// Parse `.milk` text. Never fails hard — unknown keys are kept as scalars
/// when numeric and dropped otherwise, matching MilkDrop's lenient reader.
pub fn parse(text: &str) -> MilkPreset {
    let mut scalars = HashMap::new();
    // (sort key, line) per block; files list lines in order, but sort by the
    // numeric suffix to be safe.
    let mut init: Vec<(u32, &str)> = Vec::new();
    let mut frame: Vec<(u32, &str)> = Vec::new();
    let mut pixel: Vec<(u32, &str)> = Vec::new();
    let mut warp: Vec<(u32, &str)> = Vec::new();
    let mut comp: Vec<(u32, &str)> = Vec::new();
    // Custom-code lines: [slot][block] where block 0/1/2 = init/frame/point.
    let mut wave_code: [[Vec<(u32, &str)>; 3]; MAX_CUSTOM] = Default::default();
    let mut shape_code: [[Vec<(u32, &str)>; 3]; MAX_CUSTOM] = Default::default();
    let mut waves: [WaveCode; MAX_CUSTOM] = Default::default();
    let mut shapes: [ShapeCode; MAX_CUSTOM] = Default::default();

    let block_idx = |b: &str| match b {
        "init" => 0,
        "per_frame" => 1,
        _ => 2,
    };

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('[') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
        // MilkDrop marks preformatted code lines with a leading backtick.
        let code_val = value.strip_prefix('`').unwrap_or(value);
        if let Some((i, block, n)) = custom_code_key(&key, "wave") {
            if i < MAX_CUSTOM {
                wave_code[i][block_idx(block)].push((n, code_val));
            }
            continue;
        }
        if let Some((i, block, n)) = custom_code_key(&key, "shape") {
            if i < MAX_CUSTOM && block != "per_point" {
                shape_code[i][block_idx(block)].push((n, code_val));
            }
            continue;
        }
        if let Some(rest) = key.strip_prefix("wavecode_") {
            if let Some((idx, field)) = rest.split_once('_')
                && let (Ok(i), Ok(v)) = (idx.parse::<usize>(), value.trim().parse::<f64>())
                && i < MAX_CUSTOM
            {
                set_wave_field(&mut waves[i], field, v);
            }
            continue;
        }
        if let Some(rest) = key.strip_prefix("shapecode_") {
            if let Some((idx, field)) = rest.split_once('_')
                && let (Ok(i), Ok(v)) = (idx.parse::<usize>(), value.trim().parse::<f64>())
                && i < MAX_CUSTOM
            {
                set_shape_field(&mut shapes[i], field, v);
            }
            continue;
        }
        if let Some((prefix, n)) = split_numbered(&key) {
            match prefix {
                "per_frame_init" => {
                    init.push((n, value));
                    continue;
                }
                "per_frame" => {
                    frame.push((n, value));
                    continue;
                }
                "per_pixel" | "per_vertex" => {
                    pixel.push((n, value));
                    continue;
                }
                // MilkDrop 2 HLSL shader blocks (line text kept verbatim —
                // the backtick prefix was already stripped above).
                "warp" => {
                    warp.push((n, code_val));
                    continue;
                }
                "comp" => {
                    comp.push((n, code_val));
                    continue;
                }
                _ => {}
            }
        }
        if let Ok(v) = value.trim().parse::<f64>() {
            scalars.insert(key, v);
        }
    }

    // EEL lines join like the original's ReadCode + StripLinefeedCharsAndComments:
    // a `//` or `\\` comment runs to the end of its numbered line, and the line
    // boundaries are then dropped with NO separator — statements span lines
    // (continuations may start with an operator) and split identifiers re-merge
    // (`...cy` + `yspeed...` reads as one variable, exactly as in MilkDrop).
    let join = |mut lines: Vec<(u32, &str)>| -> String {
        lines.sort_by_key(|(n, _)| *n);
        let mut s = String::new();
        for (_, l) in lines {
            let code = match (l.find("//"), l.find("\\\\")) {
                (Some(a), Some(b)) => &l[..a.min(b)],
                (Some(a), None) => &l[..a],
                (None, Some(b)) => &l[..b],
                (None, None) => l,
            };
            s.push_str(code);
        }
        s
    };
    // Shader text keeps real line breaks (the original feeds them to the HLSL
    // compiler as newlines; `//` comments there end at the line).
    let join_raw = |mut lines: Vec<(u32, &str)>| -> String {
        lines.sort_by_key(|(n, _)| *n);
        let mut s = String::new();
        for (_, l) in lines {
            s.push_str(l);
            s.push('\n');
        }
        s
    };
    let warp_shader = join_raw(warp);
    let comp_shader = join_raw(comp);

    for (i, blocks) in wave_code.into_iter().enumerate() {
        let [ci, cf, cp] = blocks;
        waves[i].init = join(ci);
        waves[i].per_frame = join(cf);
        waves[i].per_point = join(cp);
    }
    for (i, blocks) in shape_code.into_iter().enumerate() {
        let [ci, cf, _] = blocks;
        shapes[i].init = join(ci);
        shapes[i].per_frame = join(cf);
    }

    MilkPreset {
        scalars,
        per_frame_init: join(init),
        per_frame: join(frame),
        per_pixel: join(pixel),
        waves,
        shapes,
        warp_shader,
        comp_shader,
    }
}

/// Apply one `wavecode_I_<field>=v` scalar (field already lowercased).
fn set_wave_field(w: &mut WaveCode, field: &str, v: f64) {
    match field {
        "enabled" => w.enabled = v != 0.0,
        "samples" => w.samples = v as i32,
        "sep" => w.sep = v as i32,
        "scaling" => w.scaling = v,
        "smoothing" => w.smoothing = v,
        "r" => w.r = v,
        "g" => w.g = v,
        "b" => w.b = v,
        "a" => w.a = v,
        "bspectrum" => w.spectrum = v != 0.0,
        "busedots" => w.use_dots = v != 0.0,
        "bdrawthick" => w.draw_thick = v != 0.0,
        "badditive" => w.additive = v != 0.0,
        _ => {}
    }
}

/// Apply one `shapecode_I_<field>=v` scalar (field already lowercased).
fn set_shape_field(s: &mut ShapeCode, field: &str, v: f64) {
    match field {
        "enabled" => s.enabled = v != 0.0,
        "sides" => s.sides = v as i32,
        "additive" => s.additive = v != 0.0,
        "thickoutline" => s.thick_outline = v != 0.0,
        "textured" => s.textured = v != 0.0,
        "num_inst" => s.instances = (v as i32).clamp(1, 1024),
        "x" => s.x = v,
        "y" => s.y = v,
        "rad" => s.rad = v,
        "ang" => s.ang = v,
        "tex_ang" => s.tex_ang = v,
        "tex_zoom" => s.tex_zoom = v,
        "r" => s.r = v,
        "g" => s.g = v,
        "b" => s.b = v,
        "a" => s.a = v,
        "r2" => s.r2 = v,
        "g2" => s.g2 = v,
        "b2" => s.b2 = v,
        "a2" => s.a2 = v,
        "border_r" => s.border_r = v,
        "border_g" => s.border_g = v,
        "border_b" => s.border_b = v,
        "border_a" => s.border_a = v,
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_scalars_and_code_blocks() {
        let p = parse(
            "MILKDROP_PRESET_VERSION=201\n\
             [preset00]\n\
             fRating=3.0\n\
             fDecay=0.96\n\
             zoom=1.01\n\
             per_frame_init_1=q1=0.5\n\
             per_frame_2=rot=0.1;\n\
             per_frame_1=zoom=1.0+0.02*bass;\n\
             per_pixel_1=zoom=zoom+rad*0.1;\n\
             warp_1=`shader body\n\
             wavecode_0_enabled=1\n",
        );
        assert_eq!(p.get("fdecay", 0.0), 0.96);
        assert_eq!(p.get("zoom", 0.0), 1.01);
        assert_eq!(p.get("missing", 7.0), 7.0);
        assert_eq!(p.per_frame_init, "q1=0.5");
        // per_frame lines re-ordered by numeric suffix, joined with no
        // separator (statements may span lines, like the original).
        assert_eq!(p.per_frame, "zoom=1.0+0.02*bass;rot=0.1;");
        assert_eq!(p.per_pixel, "zoom=zoom+rad*0.1;");
        assert!(!p.scalars.contains_key("warp_1"));
        assert!(!p.scalars.contains_key("wavecode_0_enabled"));
    }

    #[test]
    fn parses_custom_waves_and_shapes() {
        let p = parse(
            "wavecode_0_enabled=1\n\
             wavecode_0_samples=256\n\
             wavecode_0_sep=8\n\
             wavecode_0_bSpectrum=1\n\
             wavecode_0_bDrawThick=1\n\
             wavecode_0_scaling=2.5\n\
             wavecode_0_g=0.25\n\
             wave_0_init1=t1=0.5;\n\
             wave_0_per_frame1=r=q1;\n\
             wave_0_per_frame2=g=t1;\n\
             wave_0_per_point1=`x=x+0.1*sin(sample*6.28);\n\
             wavecode_3_enabled=1\n\
             shapecode_1_enabled=1\n\
             shapecode_1_sides=7\n\
             shapecode_1_num_inst=3\n\
             shapecode_1_thickOutline=1\n\
             shapecode_1_border_a=0.9\n\
             shape_1_init1=t2=1;\n\
             shape_1_per_frame1=rad=0.2+0.1*bass;\n",
        );
        let w = &p.waves[0];
        assert!(w.enabled);
        assert_eq!(w.samples, 256);
        assert_eq!(w.sep, 8);
        assert!(w.spectrum);
        assert!(w.draw_thick);
        assert_eq!(w.scaling, 2.5);
        assert_eq!(w.g, 0.25);
        assert_eq!(w.init, "t1=0.5;");
        // Lines join in numeric order; the backtick prefix is stripped.
        assert_eq!(w.per_frame, "r=q1;g=t1;");
        assert_eq!(w.per_point, "x=x+0.1*sin(sample*6.28);");
        assert!(p.waves[3].enabled);
        assert!(!p.waves[1].enabled && !p.waves[2].enabled);
        let s = &p.shapes[1];
        assert!(s.enabled && s.thick_outline);
        assert_eq!(s.sides, 7);
        assert_eq!(s.instances, 3);
        assert_eq!(s.border_a, 0.9);
        assert_eq!(s.init, "t2=1;");
        assert_eq!(s.per_frame, "rad=0.2+0.1*bass;");
        // Defaults hold where the preset says nothing.
        assert_eq!(s.a, 1.0);
        assert_eq!(p.shapes[0].sides, 4);
        assert!(!p.shapes[0].enabled);
    }
}
