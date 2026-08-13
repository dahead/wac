//! `.milk` preset parsing. The format is INI-ish: an optional `[preset00]`
//! section header, `key=value` scalar lines, and numbered equation lines
//! (`per_frame_init_1=`, `per_frame_1=`, `per_pixel_1=`, …) that concatenate
//! into the three EEL code blocks. MilkDrop 2 shader blocks (`warp_1=`,
//! `comp_1=`) and custom waves/shapes (`wavecode_`/`shapecode_`) are ignored
//! for now.

use std::collections::HashMap;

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
}

impl MilkPreset {
    /// Scalar by (lowercase) key, or `default` when the preset omits it.
    pub fn get(&self, key: &str, default: f64) -> f64 {
        self.scalars.get(key).copied().unwrap_or(default)
    }
}

/// Split `per_frame_12` into (`per_frame`, 12). Returns `None` when the key
/// has no numeric suffix.
fn split_numbered(key: &str) -> Option<(&str, u32)> {
    let (prefix, num) = key.rsplit_once('_')?;
    Some((prefix, num.parse().ok()?))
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

    for line in text.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('[') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim().to_ascii_lowercase();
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
                // MilkDrop 2 shader blocks / custom waves & shapes: not ported.
                "warp" | "comp" => continue,
                _ if prefix.starts_with("wavecode") || prefix.starts_with("shapecode") => continue,
                _ if prefix.starts_with("wave") && key.contains("_per_") => continue,
                _ if prefix.starts_with("shape") && key.contains("_per_") => continue,
                _ => {}
            }
        }
        if key.starts_with("wavecode") || key.starts_with("shapecode") {
            continue;
        }
        if let Ok(v) = value.trim().parse::<f64>() {
            scalars.insert(key, v);
        }
    }

    let join = |mut lines: Vec<(u32, &str)>| -> String {
        lines.sort_by_key(|(n, _)| *n);
        let mut s = String::new();
        for (_, l) in lines {
            s.push_str(l);
            // Guard against missing trailing separators between lines.
            if !l.trim_end().ends_with(';') {
                s.push(';');
            }
            s.push('\n');
        }
        s
    };

    MilkPreset {
        scalars,
        per_frame_init: join(init),
        per_frame: join(frame),
        per_pixel: join(pixel),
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
        assert_eq!(p.per_frame_init, "q1=0.5;\n");
        // per_frame lines re-ordered by numeric suffix.
        assert_eq!(p.per_frame, "zoom=1.0+0.02*bass;\nrot=0.1;\n");
        assert_eq!(p.per_pixel, "zoom=zoom+rad*0.1;\n");
        assert!(!p.scalars.contains_key("warp_1"));
        assert!(!p.scalars.contains_key("wavecode_0_enabled"));
    }
}
