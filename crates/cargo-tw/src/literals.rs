//! Finds the class literals of `tw!`, `tw_fmt!` and `#[tw("…")]` in Rust
//! source, including inside other macros (`rsx!`), by lexing the file. Also
//! finds the plain class strings of rsx `class: "…"` attributes.

use proc_macro2::{Delimiter, TokenStream, TokenTree};
use std::path::PathBuf;

/// A byte range of a source file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

impl Span {
    /// The text of `src` there.
    pub fn of(self, src: &str) -> &str {
        &src[self.start..self.end]
    }

    /// The line of `src` it starts on, counted from 1.
    pub fn line(self, src: &str) -> usize {
        src[..self.start].matches('\n').count() + 1
    }

    /// The line and the column (in characters) of `src` it starts at, both counted from 1.
    pub fn line_column(self, src: &str) -> (usize, usize) {
        let before = &src[..self.start];
        (self.line(src), before[before.rfind('\n').map_or(0, |i| i + 1)..].chars().count() + 1)
    }

    /// `src` with the text at each of `edits` replaced. They don't overlap.
    pub fn rewrite(src: &str, edits: &[(Span, String)]) -> String {
        let mut edits: Vec<&(Span, String)> = edits.iter().collect();
        edits.sort_by_key(|(span, _)| *span);
        let mut out = String::with_capacity(src.len());
        let mut at = 0;
        for (span, new) in edits {
            out.push_str(&src[at..span.start]);
            out.push_str(new);
            at = span.end;
        }
        out.push_str(&src[at..]);
        out
    }
}

impl From<std::ops::Range<usize>> for Span {
    fn from(range: std::ops::Range<usize>) -> Span {
        Span { start: range.start, end: range.end }
    }
}

/// `[start, end]`, as the generator reads and writes byte ranges.
impl serde::Serialize for Span {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        (self.start, self.end).serialize(serializer)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Literal {
    /// The literal token (quotes included) in the file.
    pub span: Span,
    /// A macro's own literal, where `{…}` are placeholders (expressions in
    /// `tw_fmt!`, const names in `tw!` and `#[tw]`). `false` for a string in a
    /// `tw_fmt!` argument, which is a plain class list.
    pub format: bool,
}

/// A Rust source file that has class literals.
#[derive(Debug)]
pub struct Source {
    pub path: PathBuf,
    pub text: String,
    /// In source order; at least one.
    pub literals: Vec<Literal>,
}

impl Source {
    /// Reads the file at `path`. `None` if it has no class literals, or is
    /// gone. The error is what is wrong with a file that is not UTF-8 or
    /// doesn't lex, to follow the file's name in a warning.
    pub fn read(path: PathBuf) -> Result<Option<Source>, String> {
        let Ok(bytes) = std::fs::read(&path) else { return Ok(None) };
        // No `tw`, no literals (see `find`): such a file is not reported for
        // not being UTF-8 either.
        if !bytes.windows(2).any(|pair| pair == b"tw") {
            return Ok(None);
        }
        let text = String::from_utf8(bytes).map_err(|_| "is not UTF-8")?;
        let literals = find(&text)?;
        Ok((!literals.is_empty()).then_some(Source { path, text, literals }))
    }
}

/// `src` as tokens; the error says where in `src` it stops being Rust.
fn lex(src: &str) -> Result<TokenStream, String> {
    src.parse().map_err(|e: proc_macro2::LexError| {
        let at = e.span().start();
        format!("doesn't lex at line {}, column {}", at.line, at.column + 1)
    })
}

/// Class literals in `src`, in source order: the `tw!`/`tw_fmt!`/`#[tw]`
/// literals, and string literals in a `tw_fmt!` argument's branches (which the
/// macro checks as class lists too).
pub fn find(src: &str) -> Result<Vec<Literal>, String> {
    // Each one follows a `tw` or a `tw_fmt`, with whatever whitespace and
    // comments in between. The other files are not lexed (and not reported
    // when they don't lex).
    if !src.contains("tw") {
        return Ok(Vec::new());
    }
    let stream = lex(src)?;
    let mut out = Vec::new();
    walk(stream, &mut out);
    out.sort_by_key(|l| l.span);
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
                    if let Some(l) = first_string(g.stream(), true) {
                        out.push(l);
                    }
                    if id == "tw_fmt" {
                        branch_literals(g.stream(), out);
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
                                if let Some(l) = first_string(args.stream(), true) {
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
    string_literal(&lit, format)
}

fn string_literal(lit: &proc_macro2::Literal, format: bool) -> Option<Literal> {
    let text = lit.to_string();
    if !(text.starts_with('"') || text.starts_with("r\"") || text.starts_with("r#")) {
        return None;
    }
    // Byte offsets within this `parse()` (proc-macro2's `span-locations`).
    Some(Literal { span: lit.span().byte_range().into(), format })
}

/// The string literals in the branches of `tw_fmt!(fmt, args…)`'s arguments.
fn branch_literals(stream: TokenStream, out: &mut Vec<Literal>) {
    let parser = syn::punctuated::Punctuated::<syn::Expr, syn::Token![,]>::parse_terminated;
    let Ok(args) = syn::parse::Parser::parse2(parser, stream) else { return };
    for arg in args.iter().skip(1) {
        // `name = expr`
        let e = match arg {
            syn::Expr::Assign(a) => &*a.right,
            e => e,
        };
        for lit in tailwind_typed_core::tails::literals(e) {
            if let Some(l) = string_literal(&lit.token(), false) {
                out.push(l);
            }
        }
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

/// One `class:` attribute's plain string literals.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Attribute {
    /// Where they are, quotes included, in source order.
    pub literals: Vec<Span>,
    /// Why wrapping them in `tw!` would not compile, if it wouldn't.
    pub unwrappable: Option<&'static str>,
}

/// A conditional with a branch that is neither a string nor `tw!(…)`:
/// wrapping the strings gives the branches different types.
const MIXED: &str = "another branch of this class attribute is not a string literal";
/// rsx merges several `class:` attributes of an element only as plain strings.
const REPEATED: &str = "the element has several class attributes, which rsx only merges as plain strings; \
                        combine them in one tw_fmt!";

/// The plain class strings of rsx `class:` attributes in elements, class
/// lists nothing checks: per attribute, the byte ranges (quotes included) of
/// its string literals in tail position (`class: "flex p-2"`, and the branches
/// of `class: if full { "w-full" } else { "w-4" }`, see
/// [`tailwind_typed_core::tails`]), in source order. Also where the
/// `unchecked` of each `unchecked(` call is. A component's `class` prop
/// (`Card { class: "…" }`) is left out: it may take a plain string.
pub fn raw_classes(src: &str) -> Result<(Vec<Attribute>, Vec<Span>), String> {
    let stream = lex(src)?;
    let (mut raw, mut unchecked) = (Vec::new(), Vec::new());
    walk_raw(stream, false, &mut raw, &mut unchecked);
    raw.sort_by_key(|a: &Attribute| a.literals[0]);
    unchecked.sort();
    Ok((raw, unchecked))
}

/// The string literals of the attribute value `tokens` (what follows
/// `class:`, up to the next `,`): those in tail position of the expression it
/// starts with, and a string right at its start. Nothing for a macro call
/// (`tw!(…)`).
fn attribute_literals(tokens: &[TokenTree]) -> Attribute {
    let mut out = Vec::new();
    // Tails that are strings, and tails that are something else than `tw!(…)` or `None`.
    let (mut strings, mut others) = (0, 0);
    // A string right after `class:`, even if the rest doesn't parse.
    if let Some(TokenTree::Literal(lit)) = tokens.first() {
        if let Some(l) = string_literal(lit, false) {
            out.push(l.span);
        }
    }
    // The leading expression; anything after it (a child without a comma
    // before it) is not part of the value.
    let parser = |input: syn::parse::ParseStream| {
        let e: syn::Expr = input.parse()?;
        input.parse::<TokenStream>()?;
        Ok(e)
    };
    if let Ok(e) = syn::parse::Parser::parse2(parser, tokens.iter().cloned().collect()) {
        if !matches!(e, syn::Expr::Macro(_)) {
            tailwind_typed_core::tails::visit(&mut e.clone(), &mut |tail| match tail {
                syn::Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(lit), .. }) => {
                    if let Some(l) = string_literal(&lit.token(), false) {
                        out.push(l.span);
                        strings += 1;
                    }
                }
                syn::Expr::Macro(m) if m.mac.path.segments.last().is_some_and(|s| s.ident == "tw") => {}
                syn::Expr::Path(p) if p.path.is_ident("None") => {}
                _ => others += 1,
            });
        }
    }
    out.sort();
    out.dedup();
    Attribute { literals: out, unwrappable: (strings > 0 && others > 0).then_some(MIXED) }
}

/// `element`: `stream` is the body of an rsx element.
fn walk_raw(stream: TokenStream, element: bool, raw: &mut Vec<Attribute>, unchecked: &mut Vec<Span>) {
    let tokens: Vec<TokenTree> = stream.into_iter().collect();
    // This element's `class:` attributes: how many, and where its own start in `raw`.
    let (mut attributes, mut own) = (0, Vec::new());
    for (i, t) in tokens.iter().enumerate() {
        match t {
            TokenTree::Ident(id) if element && id == "class" => {
                // `class: …`, but not `class::x`.
                let colon = matches!(tokens.get(i + 1), Some(TokenTree::Punct(p)) if p.as_char() == ':' && p.spacing() == proc_macro2::Spacing::Alone);
                let prev_colon = i > 0 && matches!(&tokens[i - 1], TokenTree::Punct(p) if p.as_char() == ':');
                if colon && !prev_colon {
                    let value = &tokens[i + 2..];
                    let end = value
                        .iter()
                        .position(|t| matches!(t, TokenTree::Punct(p) if p.as_char() == ','))
                        .unwrap_or(value.len());
                    attributes += 1;
                    let found = attribute_literals(&value[..end]);
                    if !found.literals.is_empty() {
                        own.push(raw.len());
                        raw.push(found);
                    }
                }
            }
            TokenTree::Ident(id) if id == "unchecked" => {
                if matches!(tokens.get(i + 1), Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis) {
                    unchecked.push(id.span().byte_range().into());
                }
            }
            _ => {}
        }
        if let TokenTree::Group(g) = t {
            // `div { … }`: braces after a lowercase name (an element, not a
            // component, a struct literal or a macro call's `tw!{…}`).
            let body = g.delimiter() == Delimiter::Brace
                && i > 0
                && matches!(&tokens[i - 1], TokenTree::Ident(id) if id.to_string().starts_with(|c: char| c.is_ascii_lowercase()));
            walk_raw(g.stream(), body, raw, unchecked);
        }
    }
    if attributes > 1 {
        for i in own {
            raw[i].unwrappable = Some(REPEATED);
        }
    }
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
        let found: Vec<_> = find(src).unwrap().into_iter().map(|l| (l.span.of(src), l.format)).collect();
        assert_eq!(
            found,
            [(r#""p-2 flex""#, true), (r##"r#"{if x { "a" } else { "" }} mt-1"#"##, true), (r#""size-4""#, true),]
        );
    }

    #[test]
    fn finds_branch_literals() {
        let src = r#"
fn f() {
    tw_fmt!("{BASE} {} {x}", if full { "w-full" } else { "w-4" }, x = match s { A => "p-2", _ => BASE });
    tw_fmt!("{}", full.then_some("mt-1"));
    tw_fmt!("{}", unchecked("legacy"));
}
"#;
        let found: Vec<_> = find(src).unwrap().into_iter().map(|l| l.span.of(src)).collect();
        assert_eq!(
            found,
            [r#""{BASE} {} {x}""#, r#""w-full""#, r#""w-4""#, r#""p-2""#, r#""{}""#, r#""mt-1""#, r#""{}""#]
        );
    }

    #[test]
    fn finds_raw_classes() {
        let src = r#"
rsx! {
    div { class: "flex p-2", span { class: tw!("p-2"), "class: no" } }
    div { class: tw_fmt!("{}", unchecked(&c)) }
    Card { class: "a component prop" }
}
let c = Config { class: "a struct field" };
fn g(x: &C) { let _ = x.class::<u8>(); }
"#;
        let (raw, unchecked) = raw_classes(src).unwrap();
        assert_eq!(texts(src, &raw), [vec![r#""flex p-2""#]]);
        assert_eq!(unchecked.len(), 1);
    }

    fn texts<'a>(src: &'a str, raw: &[Attribute]) -> Vec<Vec<&'a str>> {
        raw.iter().map(|a| a.literals.iter().map(|r| r.of(src)).collect()).collect()
    }

    #[test]
    fn attributes_that_cannot_be_wrapped() {
        let src = r#"
rsx! {
    p { class: if a { "flex" } else { props.class.as_str() } }
    p { class: match s { A => "p-2", B => tw!("p-4"), _ => None } }
    p { class: "flex", class: if active { "p-2" } }
    p { class: tw!("flex"), id: "x", class: "p-2" }
    p { class: "a".to_string() }
}
"#;
        let (raw, _) = raw_classes(src).unwrap();
        let why: Vec<_> = raw.iter().map(|a| a.unwrappable).collect();
        assert_eq!(why, [Some(MIXED), None, Some(REPEATED), Some(REPEATED), Some(REPEATED), None]);
    }

    #[test]
    fn finds_raw_classes_in_branches() {
        let src = r#"
rsx! {
    p { class: if full { "w-full" } else { "w-4" }, "text" }
    p { class: match s { A => "p-2", B => tw!("p-4").as_str(), _ => "" }, id: "x" }
    p { class: if a { tw!("flex") } else { "legacy-card" } }
    p { class: active.then_some("font-bold") }
    p { class: if a { "mt-1" } }
    p { class: "flex {x}", "text" }
    p { class: "a".to_string() }
    p { class: tw!("p-2"), class: tw_fmt!("{}", if a { "x" } else { "y" }) }
    p { class: format!("{} p-2", if a { "x" } else { "y" }) }
    p { class: "no-comma" span { class: "inner" } }
    p { class: if a { "x" } else { "y" } span {} }
    p { class: "broken" + + }
}
"#;
        let (raw, _) = raw_classes(src).unwrap();
        assert_eq!(
            texts(src, &raw),
            [
                vec![r#""w-full""#, r#""w-4""#],
                vec![r#""p-2""#, r#""""#],
                vec![r#""legacy-card""#],
                vec![r#""font-bold""#],
                vec![r#""mt-1""#],
                vec![r#""flex {x}""#],
                vec![r#""a""#],
                vec![r#""no-comma""#],
                vec![r#""inner""#],
                vec![r#""x""#, r#""y""#],
                vec![r#""broken""#],
            ]
        );
    }

    #[test]
    fn byte_offsets_with_multibyte_chars() {
        let src = "// é ü\nconst A: Tw = /* ö */ tw!(\"p-2\");";
        let l = find(src).unwrap()[0];
        assert_eq!(l.span.of(src), "\"p-2\"");
        assert_eq!(l.span.line(src), 2);
    }

    #[test]
    fn a_lex_error_is_at_its_place_in_the_file() {
        // Whatever was lexed before in the process.
        find("const A: Tw = tw!(\"p-2\");").unwrap();
        assert_eq!(find("fn tw() {}\nconst A: &str = \"open;\n").unwrap_err(), "doesn't lex at line 2, column 17");
        // Without a `tw`, there is no literal to find: not lexed.
        assert_eq!(find("const A: &str = \"open;\n"), Ok(vec![]));
    }

    #[test]
    fn rewrites_spans_in_any_order() {
        let src = "a bb ccc";
        let edits = [(Span { start: 5, end: 8 }, "C".to_string()), (Span { start: 0, end: 1 }, "AA".to_string())];
        assert_eq!(Span::rewrite(src, &edits), "AA bb C");
        assert_eq!(serde_json::to_string(&edits[0].0).unwrap(), "[5,8]");
    }

    #[test]
    fn splits_delimiters() {
        assert_eq!(split_delimiters(r##"r#"a b"#"##), ("r#\"", "a b", "\"#"));
        assert_eq!(split_delimiters(r#""a b""#), ("\"", "a b", "\""));
    }
}
