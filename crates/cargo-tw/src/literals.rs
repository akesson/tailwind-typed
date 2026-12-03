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
    let mut out = Vec::new();
    walk(stream, &mut out);
    out.sort_by_key(|l| l.start);
    Ok(out)
}

fn walk(stream: TokenStream, out: &mut Vec<Literal>) {
    let tokens: Vec<TokenTree> = stream.into_iter().collect();
    for (i, t) in tokens.iter().enumerate() {
        match t {
            // `tw!(…)`, `tw_fmt![…]`, `tailwind_typed::tw!{…}`
            TokenTree::Ident(id) if id == "tw" || id == "tw_fmt" => {
                let bang = matches!(tokens.get(i + 1), Some(TokenTree::Punct(p)) if p.as_char() == '!');
                if let (true, Some(TokenTree::Group(g))) = (bang, tokens.get(i + 2)) {
                    if let Some(l) = first_string(g.stream(), id == "tw_fmt") {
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
                                if let Some(l) = first_string(args.stream(), false) {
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
            walk(g.stream(), out);
        }
    }
}

fn first_string(stream: TokenStream, format: bool) -> Option<Literal> {
    let Some(TokenTree::Literal(lit)) = stream.into_iter().next() else { return None };
    let text = lit.to_string();
    if !(text.starts_with('"') || text.starts_with("r\"") || text.starts_with("r#")) {
        return None;
    }
    // Byte offsets within this `parse()` (proc-macro2's `span-locations`).
    let range = lit.span().byte_range();
    Some(Literal { start: range.start, end: range.end, format })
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
            [(r#""p-2 flex""#, false), (r##"r#"{if x { "a" } else { "" }} mt-1"#"##, true), (r#""size-4""#, false),]
        );
    }

    #[test]
    fn byte_offsets_with_multibyte_chars() {
        let src = "// é ü\nconst A: Tw = /* ö */ tw!(\"p-2\");";
        let l = &find(src).unwrap()[0];
        assert_eq!(&src[l.start..l.end], "\"p-2\"");
    }

    #[test]
    fn splits_delimiters() {
        assert_eq!(split_delimiters(r##"r#"a b"#"##), ("r#\"", "a b", "\"#"));
        assert_eq!(split_delimiters(r#""a b""#), ("\"", "a b", "\""));
    }
}
