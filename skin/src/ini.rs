//! Minimal INI parser matching Webamp's `parseIni` semantics, shared by the
//! `region.txt` and `pledit.txt` parsers.
//!
//! Rules (mirroring Webamp): section/key names are trimmed and lowercased; a key
//! line is `key = value`; a leading `;` marks a comment; only the first `=`
//! separates key and value, and anything after a *second* `=` in the value is
//! dropped; surrounding single/double quotes are stripped. Properties before the
//! first section header are ignored.

use std::collections::HashMap;

/// `section -> (key -> value)`, all section/key names lowercased.
pub type Ini = HashMap<String, HashMap<String, String>>;

/// Parse INI text into nested maps.
pub fn parse(text: &str) -> Ini {
    let mut data: Ini = HashMap::new();
    let mut section: Option<String> = None;

    for raw in text.split(['\r', '\n']) {
        let line = raw.trim();
        if let Some(name) = section_header(line) {
            section = Some(name.trim().to_ascii_lowercase());
            data.entry(section.clone().unwrap()).or_default();
            continue;
        }
        let Some(sec) = section.as_ref() else {
            continue; // properties before any section are ignored
        };
        let Some(eq) = line.find('=') else {
            continue;
        };
        let key = line[..eq].trim();
        if key.is_empty() || key.starts_with(';') {
            continue;
        }
        // Value: up to a second `=`, trimmed, with one layer of surrounding quotes removed.
        let rest = &line[eq + 1..];
        let value = rest.split('=').next().unwrap_or("").trim();
        let value = strip_quotes(value);
        data.entry(sec.clone())
            .or_default()
            .insert(key.to_ascii_lowercase(), value.to_string());
    }
    data
}

/// Return the inner name if `line` is a `[Section]` header.
fn section_header(line: &str) -> Option<&str> {
    let inner = line.strip_prefix('[')?.strip_suffix(']')?;
    (!inner.is_empty()).then_some(inner)
}

/// Strip a single matching pair of leading/trailing single or double quotes.
fn strip_quotes(s: &str) -> &str {
    s.strip_prefix('"')
        .and_then(|t| t.strip_suffix('"'))
        .or_else(|| s.strip_prefix('\'').and_then(|t| t.strip_suffix('\'')))
        .unwrap_or(s)
}

#[cfg(test)]
mod tests {
    use super::parse;

    #[test]
    fn sections_keys_lowercased_and_quotes_stripped() {
        let ini = parse("[Text]\nNormal = \"#00FF00\"\n; comment\nFont=Arial");
        let text = &ini["text"];
        assert_eq!(text["normal"], "#00FF00");
        assert_eq!(text["font"], "Arial");
        assert!(!text.contains_key("; comment"));
    }

    #[test]
    fn property_before_section_ignored() {
        let ini = parse("Orphan=1\n[S]\nk=v");
        assert!(!ini.contains_key("orphan"));
        assert_eq!(ini["s"]["k"], "v");
    }
}
