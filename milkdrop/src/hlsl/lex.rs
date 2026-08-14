//! Tokenizer for the MD2 preset-shader HLSL subset. Comments are stripped
//! and simple object-like `#define`s expanded before tokens reach the parser.

#[derive(Debug, Clone, PartialEq)]
pub enum Tok {
    Ident(String),
    /// Numeric literal, normalized (no `f`/`F` suffix); `is_float` remembers
    /// whether it was written with a decimal point/exponent.
    Num {
        text: String,
        is_float: bool,
    },
    Punct(&'static str),
}

/// Strip `//` and `/* */` comments (string literals don't occur in presets).
pub fn strip_comments(src: &str) -> String {
    let b = src.as_bytes();
    let mut out = String::with_capacity(src.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'/' && i + 1 < b.len() && b[i + 1] == b'/' {
            while i < b.len() && b[i] != b'\n' {
                i += 1;
            }
        } else if b[i] == b'/' && i + 1 < b.len() && b[i + 1] == b'*' {
            i += 2;
            while i + 1 < b.len() && !(b[i] == b'*' && b[i + 1] == b'/') {
                i += 1;
            }
            i = (i + 2).min(b.len());
            out.push(' ');
        } else {
            out.push(b[i] as char);
            i += 1;
        }
    }
    out
}

/// Multi-character operators, longest first.
const PUNCTS: &[&str] = &[
    "+=", "-=", "*=", "/=", "==", "!=", "<=", ">=", "&&", "||", "++", "--", "(", ")", "{", "}",
    "[", "]", ",", ";", ".", "+", "-", "*", "/", "%", "<", ">", "=", "?", ":", "!",
];

pub fn lex(src: &str) -> Result<Vec<Tok>, String> {
    let src = strip_comments(src);
    // Collect object-like #defines, drop those lines, then substitute.
    let mut defines: Vec<(String, String)> = Vec::new();
    let mut code = String::with_capacity(src.len());
    // Minimal conditional support: literal `#if 0` / `#if 1` blocks.
    let mut keep_stack: Vec<bool> = Vec::new();
    for line in src.lines() {
        let t = line.trim_start();
        if let Some(cond) = t.strip_prefix("#if") {
            match cond.trim() {
                "0" => keep_stack.push(false),
                "1" => keep_stack.push(true),
                other => return Err(format!("unsupported #if {other}")),
            }
            continue;
        }
        if t.starts_with("#else") {
            if let Some(k) = keep_stack.last_mut() {
                *k = !*k;
            }
            continue;
        }
        if t.starts_with("#endif") {
            keep_stack.pop();
            continue;
        }
        if keep_stack.iter().any(|k| !k) {
            continue;
        }
        if let Some(rest) = t.strip_prefix("#define") {
            let rest = rest.trim();
            let name: String = rest
                .chars()
                .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
                .collect();
            if name.is_empty() {
                return Err("malformed #define".into());
            }
            let after = &rest[name.len()..];
            if after.starts_with('(') {
                return Err(format!("function-like #define {name} not supported"));
            }
            defines.push((name, after.trim().to_string()));
        } else if t.starts_with('#') {
            return Err(format!("unsupported preprocessor directive: {t}"));
        } else {
            code.push_str(line);
            code.push('\n');
        }
    }

    let mut toks = Vec::new();
    let b = code.as_bytes();
    let mut i = 0;
    'outer: while i < b.len() {
        let c = b[i] as char;
        if c.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while i < b.len() && (b[i].is_ascii_alphanumeric() || b[i] == b'_') {
                i += 1;
            }
            let word = &code[start..i];
            // Expand object-like defines (recursively via re-lex of the value).
            if let Some((_, val)) = defines.iter().find(|(n, _)| n == word) {
                let sub = lex(val)?;
                toks.extend(sub);
            } else {
                toks.push(Tok::Ident(word.to_string()));
            }
            continue;
        }
        if c.is_ascii_digit() || (c == '.' && i + 1 < b.len() && b[i + 1].is_ascii_digit()) {
            let start = i;
            let mut is_float = false;
            while i < b.len() && b[i].is_ascii_digit() {
                i += 1;
            }
            if i < b.len() && b[i] == b'.' {
                is_float = true;
                i += 1;
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
            }
            if i < b.len() && (b[i] == b'e' || b[i] == b'E') {
                is_float = true;
                i += 1;
                if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
                    i += 1;
                }
                while i < b.len() && b[i].is_ascii_digit() {
                    i += 1;
                }
            }
            let mut text = code[start..i].to_string();
            // Drop HLSL float suffixes; a bare trailing '.' needs a digit.
            if i < b.len() && (b[i] == b'f' || b[i] == b'F' || b[i] == b'h' || b[i] == b'H') {
                is_float = true;
                i += 1;
            }
            if text.ends_with('.') {
                text.push('0');
            }
            if text.starts_with('.') {
                text.insert(0, '0');
            }
            // WGSL rejects leading zeros on integer literals (02 → 2).
            if !is_float && text.len() > 1 && text.starts_with('0') {
                let trimmed = text.trim_start_matches('0');
                text = if trimmed.is_empty() {
                    "0".into()
                } else {
                    trimmed.into()
                };
            }
            toks.push(Tok::Num { text, is_float });
            continue;
        }
        for p in PUNCTS {
            if code[i..].starts_with(p) {
                toks.push(Tok::Punct(p));
                i += p.len();
                continue 'outer;
            }
        }
        return Err(format!("unexpected character {c:?}"));
    }
    Ok(toks)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lexes_numbers_and_defines() {
        let toks = lex("#define K 2.0\nfloat a = K*3f + .5;").unwrap();
        let nums: Vec<_> = toks
            .iter()
            .filter_map(|t| match t {
                Tok::Num { text, .. } => Some(text.as_str()),
                _ => None,
            })
            .collect();
        assert_eq!(nums, ["2.0", "3", "0.5"]);
    }

    #[test]
    fn strips_comments() {
        let toks = lex("a /* b */ = 1; // c\n").unwrap();
        assert_eq!(toks.len(), 4);
    }
}
