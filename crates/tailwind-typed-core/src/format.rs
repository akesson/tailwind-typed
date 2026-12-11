//! `tw_fmt!` format strings: classes and `{…}` placeholders. Shared by the
//! macro and `cargo tw`, so both agree on what a placeholder is.

use crate::Diagnostic;

pub struct Placeholder {
    /// Text between the braces.
    pub inner: String,
    pub start: usize,
    pub end: usize,
}

pub struct Format {
    /// The literal with every placeholder blanked (same byte offsets): what gets checked.
    pub checked: String,
    /// The literal text between placeholders (one more than placeholders), as written.
    pub pieces: Vec<String>,
    pub placeholders: Vec<Placeholder>,
}

/// Splits a format string into checkable text and placeholders: `{}`, `{0}`,
/// `{name}` (an argument or a captured variable) or any expression
/// (`{item.class()}`, `{Size::Md.tw()}`).
pub fn parse_format(value: &str) -> Result<Format, Diagnostic> {
    let bytes = value.as_bytes();
    let mut checked = bytes.to_vec();
    let mut pieces = Vec::new();
    let mut placeholders = Vec::new();
    let mut i = 0;
    let mut copied = 0;
    let glued = |i: usize| i > 0 && !bytes[i - 1].is_ascii_whitespace();
    // The quote that opened a string in the current class (`content-['{}']`):
    // braces inside it are characters of the class. Whitespace ends the class.
    let mut quote = None;
    while i < bytes.len() {
        if let Some(q) = quote {
            if bytes[i] == q || bytes[i].is_ascii_whitespace() {
                quote = None;
            }
            i += 1;
            continue;
        }
        match bytes[i] {
            q @ (b'\'' | b'"') => {
                quote = Some(q);
                i += 1;
            }
            b'{' | b'}' if bytes.get(i + 1) == Some(&bytes[i]) => i += 2,
            // A brace inside a class (`content-['}']`) is a character of it.
            b'}' if glued(i) => i += 1,
            b'{' if glued(i) && matching_brace(bytes, i).is_none() => i += 1,
            b'}' => {
                return Err(Diagnostic {
                    start: i,
                    end: i + 1,
                    message: "unmatched `}` in format string (write `}}`)".into(),
                    fix: None,
                })
            }
            b'{' => {
                let end = matching_brace(bytes, i).ok_or_else(|| Diagnostic {
                    start: i,
                    end: value.len(),
                    message: "unclosed `{` in format string".into(),
                    fix: None,
                })?;
                let touches = |b: Option<&u8>| b.is_some_and(|b| !b.is_ascii_whitespace());
                if touches(i.checked_sub(1).and_then(|p| bytes.get(p))) || touches(bytes.get(end)) {
                    return Err(Diagnostic {
                        start: i,
                        end,
                        message: format!(
                            "`{}` is glued to a class: interpolate whole class lists separated by spaces, \
                             so every class is written out where tw! can check it",
                            &value[i..end]
                        ),
                        fix: None,
                    });
                }
                let inner = &value[i + 1..end - 1];
                if has_format_spec(inner) {
                    return Err(Diagnostic {
                        start: i,
                        end,
                        message: format!("`{}`: format specs don't apply to class lists", &value[i..end]),
                        fix: None,
                    });
                }
                pieces.push(value[copied..i].to_string());
                copied = end;
                placeholders.push(Placeholder { inner: inner.to_string(), start: i, end });
                checked[i..end].fill(b' ');
                i = end;
            }
            _ => i += 1,
        }
    }
    pieces.push(value[copied..].to_string());
    let checked = String::from_utf8(checked).expect("only ASCII bytes were replaced");
    Ok(Format { checked, pieces, placeholders })
}

/// Index just past the `}` closing the `{` at `open`, skipping nested braces
/// and string/char literals inside an expression.
pub fn matching_brace(bytes: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0;
    let mut i = open;
    while i < bytes.len() {
        match bytes[i] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            b'"' => {
                i += 1;
                while i < bytes.len() && bytes[i] != b'"' {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
            }
            b'\'' if bytes.get(i + 2) == Some(&b'\'') => i += 2,
            _ => {}
        }
        i += 1;
    }
    None
}

/// `{name:>4}`, `{0:?}`: an argument with a format spec (a `::` path is not one).
fn has_format_spec(inner: &str) -> bool {
    match inner.find(':') {
        Some(p) if inner[p + 1..].starts_with(':') => false,
        Some(p) => {
            let arg = inner[..p].trim();
            let arg = arg.strip_prefix("r#").unwrap_or(arg);
            arg.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
        }
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::parse_format;

    #[test]
    fn braces_in_a_class_are_text() {
        let f = parse_format("content-['{'] {x} content-['}'] content-['{{']").unwrap();
        assert_eq!(f.pieces, ["content-['{'] ", " content-['}'] content-['{{']"]);
        assert_eq!(f.placeholders[0].inner, "x");
        // a balanced placeholder glued to a class is still an error
        assert!(parse_format("p-{size}").err().unwrap().message.contains("glued"));
        assert!(parse_format("p-2 }").is_err());
    }

    #[test]
    fn braces_in_a_quoted_string_in_a_class_are_text() {
        for s in
            ["content-['{}'] p-2", "content-[\"{x}\"]", "content-['{'] content-['}}']", "after:content-['{a}_{b}']"]
        {
            let f = parse_format(s).unwrap();
            assert!(f.placeholders.is_empty(), "{s}");
            assert_eq!(f.checked, s);
            assert_eq!(f.pieces, [s]);
        }
        // the quote ends with the class: a placeholder after it still counts
        let f = parse_format("content-['{}'] {x} content-[\"a\"] {y}").unwrap();
        let inner: Vec<_> = f.placeholders.iter().map(|p| p.inner.as_str()).collect();
        assert_eq!(inner, ["x", "y"]);
        assert_eq!(f.checked, "content-['{}']     content-[\"a\"]    ");
        // an unclosed quote ends at whitespace
        let f = parse_format("x' {y}").unwrap();
        assert_eq!(f.placeholders[0].inner, "y");
        // a quote in another class doesn't protect this one's placeholder
        assert!(parse_format("content-['a'] p-{n}").err().unwrap().message.contains("glued"));
    }

    #[test]
    fn glued_placeholders_are_errors() {
        for s in ["p-{n}", "p-{s.as_str()}", "{n}-2", "flex p-{n} gap-2"] {
            assert!(parse_format(s).err().unwrap().message.contains("glued"), "{s}");
        }
    }

    #[test]
    fn placeholders_with_quotes_parse() {
        let f = parse_format("flex {if full { \"w-full\" } else { \"\" }} {'x'} p-2").unwrap();
        let inner: Vec<_> = f.placeholders.iter().map(|p| p.inner.as_str()).collect();
        assert_eq!(inner, ["if full { \"w-full\" } else { \"\" }", "'x'"]);
        assert_eq!(f.pieces, ["flex ", " ", " p-2"]);
    }
}
