//! Finds the class literals of `tw!`, `tw_fmt!` and `#[tw("…")]` in Rust
//! source, including inside other macros (`rsx!`), by lexing the file.

use proc_macro2::{Delimiter, TokenStream, TokenTree};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Literal {
    /// Byte range of the literal token (quotes included) in the file.
    pub start: usize,
    pub end: usize,
    /// `tw_fmt!`: `{…}` are placeholders.
    pub format: bool,
}

/// The class literals in `src`, in source order.
pub fn find(src: &str) -> Result<Vec<Literal>, String> {
    let stream: TokenStream = src.parse().map_err(|e| format!("{e:?}"))?;
    let offsets = LineOffsets::new(src);
    let mut out = Vec::new();
    walk(stream, &offsets, &mut out);
    out.sort_by_key(|l| l.start);
    Ok(out)
}

fn walk(stream: TokenStream, offsets: &LineOffsets, out: &mut Vec<Literal>) {
    let tokens: Vec<TokenTree> = stream.into_iter().collect();
    for (i, t) in tokens.iter().enumerate() {
        match t {
            // `tw!(…)`, `tw_fmt![…]`, `tailwind_typed::tw!{…}`
            TokenTree::Ident(id) if id == "tw" || id == "tw_fmt" => {
                let bang = matches!(tokens.get(i + 1), Some(TokenTree::Punct(p)) if p.as_char() == '!');
                if let (true, Some(TokenTree::Group(g))) = (bang, tokens.get(i + 2)) {
                    if let Some(l) = first_string(g.stream(), offsets, id == "tw_fmt") {
                        out.push(l);
                    }
                }
            }
            // `#[tw("…")]`
            TokenTree::Punct(p) if p.as_char() == '#' => {
                if let Some(TokenTree::Group(g)) = tokens.get(i + 1) {
                    if g.delimiter() == Delimiter::Bracket {
                        let inner: Vec<TokenTree> = g.stream().into_iter().collect();
                        if let [TokenTree::Ident(id), TokenTree::Group(args)] = inner.as_slice() {
                            if id == "tw" && args.delimiter() == Delimiter::Parenthesis {
                                if let Some(l) = first_string(args.stream(), offsets, false) {
                                    out.push(l);
                                }
                            }
                        }
                    }
                }
            }
            _ => {}
        }
        if let TokenTree::Group(g) = t {
            walk(g.stream(), offsets, out);
        }
    }
}

fn first_string(stream: TokenStream, offsets: &LineOffsets, format: bool) -> Option<Literal> {
    let Some(TokenTree::Literal(lit)) = stream.into_iter().next() else { return None };
    let text = lit.to_string();
    if !(text.starts_with('"') || text.starts_with("r\"") || text.starts_with("r#")) {
        return None;
    }
    let span = lit.span();
    let start = offsets.byte(span.start());
    let end = offsets.byte(span.end());
    Some(Literal { start, end, format })
}

/// proc-macro2 reports line/column (column in chars); files need byte offsets.
struct LineOffsets<'a> {
    src: &'a str,
    starts: Vec<usize>,
}

impl<'a> LineOffsets<'a> {
    fn new(src: &'a str) -> Self {
        let starts = std::iter::once(0).chain(src.match_indices('\n').map(|(i, _)| i + 1)).collect();
        LineOffsets { src, starts }
    }

    fn byte(&self, lc: proc_macro2::LineColumn) -> usize {
        let line_start = self.starts[lc.line - 1];
        self.src[line_start..].char_indices().nth(lc.column).map_or(self.src.len(), |(i, _)| line_start + i)
    }
}

/// The literal's value (escapes processed).
pub fn value(token: &str) -> Option<String> {
    syn::parse_str::<syn::LitStr>(token).ok().map(|l| l.value())
}

/// The literal's text between its delimiters, and the delimiters.
pub fn split_delimiters(token: &str) -> (&str, &str, &str) {
    let hashes = token.strip_prefix('r').map_or(0, |r| r.len() - r.trim_start_matches('#').len());
    let open = if token.starts_with('r') { 2 + hashes } else { 1 };
    let close = 1 + hashes;
    (&token[..open], &token[open..token.len() - close], &token[token.len() - close..])
}

/// A class list split into whitespace-separated tokens; with `format`, a
/// `{…}` placeholder is one token (nested braces and strings skipped).
pub fn tokens(text: &str, format: bool) -> Vec<&str> {
    let b = text.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        if b[i].is_ascii_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        while i < b.len() && !b[i].is_ascii_whitespace() {
            if format && b[i] == b'{' && b.get(i + 1) != Some(&b'{') {
                i = matching_brace(b, i).unwrap_or(b.len());
            } else {
                i += 1;
            }
        }
        out.push(&text[start..i]);
    }
    out
}

/// Is this token a `tw_fmt!` placeholder?
pub fn is_placeholder(token: &str) -> bool {
    token.starts_with('{') && !token.starts_with("{{")
}

fn matching_brace(b: &[u8], open: usize) -> Option<usize> {
    let mut depth = 0;
    let mut i = open;
    while i < b.len() {
        match b[i] {
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            b'"' => {
                i += 1;
                while i < b.len() && b[i] != b'"' {
                    i += if b[i] == b'\\' { 2 } else { 1 };
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_literals_everywhere() {
        let src = r##"
const A: Tw = tw!("p-2 flex");
// tw!("in a comment")
fn f() -> Element {
    rsx! { div { class: tailwind_typed::tw_fmt!(r#"{if x { "a" } else { "" }} mt-1"#), "tw!(\"in a string\")" } }
}
#[derive(TwVariant)]
enum S { #[tw("size-4")] Small }
"##;
        let found: Vec<_> = find(src).unwrap().into_iter().map(|l| (&src[l.start..l.end], l.format)).collect();
        assert_eq!(
            found,
            [
                (r#""p-2 flex""#, false),
                (r##"r#"{if x { "a" } else { "" }} mt-1"#"##, true),
                (r#""size-4""#, false),
            ]
        );
    }

    #[test]
    fn byte_offsets_with_multibyte_chars() {
        let src = "// é ü\nconst A: Tw = /* ö */ tw!(\"p-2\");";
        let l = &find(src).unwrap()[0];
        assert_eq!(&src[l.start..l.end], "\"p-2\"");
    }

    #[test]
    fn splits_placeholders() {
        assert_eq!(tokens(" {BASE} p-2 {if a { \"b c\" } else { \"\" }}  mt-1 ", true), ["{BASE}", "p-2", "{if a { \"b c\" } else { \"\" }}", "mt-1"]);
        assert_eq!(split_delimiters(r##"r#"a b"#"##), ("r#\"", "a b", "\"#"));
        assert_eq!(split_delimiters(r#""a b""#), ("\"", "a b", "\""));
    }
}
