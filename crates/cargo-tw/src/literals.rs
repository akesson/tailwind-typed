//! Finds the class literals of `tw!`, `tw_fmt!` and `#[tw("…")]` in Rust
//! source, including inside other macros (`rsx!`), by lexing the file. Also
//! finds the plain class strings of rsx `class: "…"` attributes.

use proc_macro2::{Delimiter, TokenStream, TokenTree};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Literal {
    /// Byte range of the literal token (quotes included) in the file.
    pub start: usize,
    pub end: usize,
    /// A macro's own literal, where `{…}` are placeholders (expressions in
    /// `tw_fmt!`, const names in `tw!` and `#[tw]`). `false` for a string in a
    /// `tw_fmt!` argument, which is a plain class list.
    pub format: bool,
}

/// Class literals in `src`, in source order: the `tw!`/`tw_fmt!`/`#[tw]`
/// literals, and string literals in a `tw_fmt!` argument's branches (which the
/// macro checks as class lists too).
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
    let range = lit.span().byte_range();
    Some(Literal { start: range.start, end: range.end, format })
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
        for lit in tails(e) {
            if let Some(l) = string_literal(&lit.token(), false) {
                out.push(l);
            }
        }
    }
}

/// The string literals an expression can evaluate to, as `tw_fmt!` sees them:
/// in an `if`/`match` branch, a block's last expression, `Some(…)`,
/// `.then_some(…)` and `.then(|| …)`. Mirrors `collect_tails` in
/// tailwind-typed-macros.
pub fn tails(e: &syn::Expr) -> Vec<&syn::LitStr> {
    use syn::Expr;
    fn block(b: &syn::Block) -> Option<&syn::Expr> {
        match b.stmts.last() {
            Some(syn::Stmt::Expr(e, None)) => Some(e),
            _ => None,
        }
    }
    let mut out = Vec::new();
    let mut todo = vec![e];
    while let Some(e) = todo.pop() {
        match e {
            Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) => out.push(s),
            Expr::If(i) => {
                todo.extend(block(&i.then_branch));
                todo.extend(i.else_branch.as_ref().map(|(_, e)| &**e));
            }
            Expr::Match(m) => todo.extend(m.arms.iter().map(|a| &*a.body)),
            Expr::Block(b) => todo.extend(block(&b.block)),
            Expr::Paren(p) => todo.push(&p.expr),
            Expr::Group(g) => todo.push(&g.expr),
            Expr::Reference(r) => todo.push(&r.expr),
            Expr::Call(c) if c.args.len() == 1 && matches!(&*c.func, Expr::Path(p) if p.path.is_ident("Some")) => {
                todo.push(&c.args[0])
            }
            Expr::MethodCall(mc) if mc.args.len() == 1 && mc.method == "then_some" => todo.push(&mc.args[0]),
            Expr::MethodCall(mc) if mc.args.len() == 1 && mc.method == "then" => {
                if let Expr::Closure(c) = &mc.args[0] {
                    todo.push(&c.body)
                }
            }
            _ => {}
        }
    }
    out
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

/// A plain string after `class:` in rsx (`div { class: "flex p-2" }`): a class
/// list nothing checks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RawClass {
    /// Byte range of the string literal (quotes included).
    pub start: usize,
    pub end: usize,
}

/// rsx `class: "…"` string literals, and `unchecked(` calls (byte offsets).
pub fn raw_classes(src: &str) -> Result<(Vec<RawClass>, Vec<usize>), String> {
    let stream: TokenStream = src.parse().map_err(|e| format!("{e:?}"))?;
    let (mut raw, mut unchecked) = (Vec::new(), Vec::new());
    walk_raw(stream, true, &mut raw, &mut unchecked);
    raw.sort_by_key(|r| r.start);
    unchecked.sort();
    Ok((raw, unchecked))
}

fn walk_raw(stream: TokenStream, attrs: bool, raw: &mut Vec<RawClass>, unchecked: &mut Vec<usize>) {
    let tokens: Vec<TokenTree> = stream.into_iter().collect();
    for (i, t) in tokens.iter().enumerate() {
        match t {
            TokenTree::Ident(id) if attrs && id == "class" => {
                // `class: "…"`, but not `class::x` or `"class"`.
                let colon = matches!(tokens.get(i + 1), Some(TokenTree::Punct(p)) if p.as_char() == ':' && p.spacing() == proc_macro2::Spacing::Alone);
                let prev_colon = i > 0 && matches!(&tokens[i - 1], TokenTree::Punct(p) if p.as_char() == ':');
                if let (true, false, Some(TokenTree::Literal(lit))) = (colon, prev_colon, tokens.get(i + 2)) {
                    if let Some(l) = string_literal(lit, false) {
                        raw.push(RawClass { start: l.start, end: l.end });
                    }
                }
            }
            TokenTree::Ident(id) if id == "unchecked" => {
                if matches!(tokens.get(i + 1), Some(TokenTree::Group(g)) if g.delimiter() == Delimiter::Parenthesis) {
                    unchecked.push(id.span().byte_range().start);
                }
            }
            _ => {}
        }
        // A tw!/tw_fmt! call's own strings are not raw class attributes.
        if let TokenTree::Group(g) = t {
            let after_tw_macro = i >= 2
                && matches!(&tokens[i - 1], TokenTree::Punct(p) if p.as_char() == '!')
                && matches!(&tokens[i - 2], TokenTree::Ident(id) if id == "tw" || id == "tw_fmt");
            walk_raw(g.stream(), attrs && !after_tw_macro, raw, unchecked);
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
        let found: Vec<_> = find(src).unwrap().into_iter().map(|l| (&src[l.start..l.end], l.format)).collect();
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
        let found: Vec<_> = find(src).unwrap().into_iter().map(|l| &src[l.start..l.end]).collect();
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
}
fn g(x: &C) { let _ = x.class::<u8>(); }
"#;
        let (raw, unchecked) = raw_classes(src).unwrap();
        let raw: Vec<_> = raw.iter().map(|r| &src[r.start..r.end]).collect();
        assert_eq!(raw, [r#""flex p-2""#]);
        assert_eq!(unchecked.len(), 1);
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
