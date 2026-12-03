//! `tw!`, `tw_fmt!` and `#[derive(TwVariant)]`: see the `tailwind-typed` crate.

use proc_macro::TokenStream;

use proc_macro2::Span;
use quote::{format_ident, quote, quote_spanned, ToTokens};
use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
use syn::punctuated::Punctuated;
use syn::{Expr, LitStr, Token};
use tailwind_typed_core::format::parse_format;
use tailwind_typed_core::{check_classes, conflict_reason, ClassKey, Diagnostic, Manifest};

const MANIFEST_FILE: &str = "tw-manifest.json";
const MANIFEST_ENV: &str = "TAILWIND_TYPED_MANIFEST";

/// A checked class list: `tw!("flex gap-2")` → `tailwind_typed::Tw`. `{CONST}`
/// placeholders name other `Tw` consts: `tw!("{BASE} p-4")`. See the
/// `tailwind-typed` crate.
#[proc_macro]
pub fn tw(input: TokenStream) -> TokenStream {
    let lit = match syn::parse::<LitStr>(input) {
        Ok(l) => l,
        Err(e) => {
            return syn::Error::new(e.span(), "tw! takes one string literal: tw!(\"flex gap-2\")")
                .to_compile_error()
                .into()
        }
    };
    let manifest = match load_manifest(&lit) {
        Ok(m) => m,
        Err(e) => return e.into(),
    };
    let track = track_manifest(&manifest);
    match tw_value(&manifest, &lit) {
        Ok(value) => quote!({ #track #value }).into(),
        Err(errors) => quote!({ #errors ::tailwind_typed::Tw::__new("", &[]) }).into(),
    }
}

/// The `Tw` expression for a `tw!`/`#[tw]` literal: `Tw::__new("classes", &[keys])`,
/// or, with `{CONST}` placeholders, consts that join the parts at compile time.
fn tw_value(m: &Manifest, lit: &LitStr) -> Result<proc_macro2::TokenStream, proc_macro2::TokenStream> {
    let value = lit.value();
    let parsed = parse_format(&value).map_err(|d| report(lit, &value, &d))?;
    let keys = check_literal(m, lit, &value, &parsed.checked)?;
    let key_values: Vec<u64> = keys.iter().map(|k| k.key).collect();
    if parsed.placeholders.is_empty() {
        let classes = value.split_whitespace().collect::<Vec<_>>().join(" ");
        return Ok(quote!(::tailwind_typed::Tw::__new(#classes, &[#(#key_values),*])));
    }
    let mut paths = Vec::new();
    let mut errors = proc_macro2::TokenStream::new();
    for ph in &parsed.placeholders {
        let d = |message: &str| Diagnostic { start: ph.start, end: ph.end, message: message.into() };
        match syn::parse_str::<Expr>(ph.inner.trim()) {
            Ok(e) => match known(&e) {
                Known::Const(_) => paths.push((ph.inner.trim().to_string(), e)),
                Known::LocalConst(_) => errors.extend(report(
                    lit,
                    &value,
                    &d("tw! can't name `Self::` or generic consts (the value is built in a `const` item); use tw_fmt!"),
                )),
                Known::ByType => errors.extend(report(
                    lit,
                    &value,
                    &d("a tw! placeholder must name a `Tw` const (`{BASE}`, `{styles::CARD}`); use tw_fmt! for runtime values"),
                )),
            },
            Err(e) => errors.extend(report(lit, &value, &d(&format!("not a Rust path: {e}")))),
        }
    }
    if !errors.is_empty() {
        return Err(errors);
    }
    let span = lit.span();
    let p = quote!(::tailwind_typed::__private);
    // The literal runs between placeholders, collapsed, interleaved with the consts' strings.
    let mut strs = Vec::new();
    let mut at = 0;
    for (i, ph) in parsed.placeholders.iter().enumerate() {
        let run = parsed.checked[at..ph.start].split_whitespace().collect::<Vec<_>>().join(" ");
        strs.push(quote!(#run));
        let path = &paths[i].1;
        strs.push(quote_spanned!(span=> #path.__tw_str()));
        at = ph.end;
    }
    let run = parsed.checked[at..].split_whitespace().collect::<Vec<_>>().join(" ");
    strs.push(quote!(#run));
    let exprs: Vec<&Expr> = paths.iter().map(|(_, e)| e).collect();
    let mut checks = Vec::new();
    for (i, (label, e)) in paths.iter().enumerate() {
        if !keys.is_empty() {
            let msgs = keys.iter().map(|k| {
                format!("`{}` conflicts with a class in `{{{label}}}`: {}", k.class, conflict_reason(&k.props))
            });
            checks.push(quote_spanned!(span=>
                if let Some(i) = #p::first_hit(&[#e.__tw_keys()], &[#(#key_values),*]) { panic!("{}", [#(#msgs),*][i]) }
            ));
        }
        for (other, o) in paths.iter().skip(i + 1) {
            let msg = format!("`{{{label}}}` and `{{{other}}}` contain conflicting classes (same properties); which one wins depends on stylesheet order");
            checks.push(
                quote_spanned!(span=> if #p::intersect(&[#e.__tw_keys()], &[#o.__tw_keys()]) { panic!("{}", #msg) }),
            );
        }
    }
    Ok(quote_spanned!(span=> {
        const __TW_PARTS: &[&str] = &[#(#strs),*];
        const __TW_LEN: usize = #p::joined_len(__TW_PARTS);
        const __TW_BYTES: [u8; __TW_LEN] = #p::join::<__TW_LEN>(__TW_PARTS);
        const __TW_STR: &str = #p::utf8(&__TW_BYTES);
        const __TW_SETS: &[&[u64]] = &[&[#(#key_values),*] #(, #exprs.__tw_keys())*];
        const __TW_KLEN: usize = #p::keys_len(__TW_SETS);
        const __TW_KEYS: [u64; __TW_KLEN] = #p::join_keys::<__TW_KLEN>(__TW_SETS);
        const _: () = { #(#checks)* };
        ::tailwind_typed::Tw::__new(__TW_STR, &__TW_KEYS)
    }))
}

/// One `tw_fmt!` argument: `expr` or `name = expr`.
struct FmtArg {
    name: Option<syn::Ident>,
    expr: Expr,
}

impl syn::parse::Parse for FmtArg {
    fn parse(input: syn::parse::ParseStream) -> syn::Result<Self> {
        let name = if input.peek(syn::Ident) && input.peek2(Token![=]) && !input.peek2(Token![==]) {
            let name = input.parse()?;
            input.parse::<Token![=]>()?;
            Some(name)
        } else {
            None
        };
        Ok(FmtArg { name, expr: input.parse()? })
    }
}

/// A checked class list with interpolated parts, for rsx `class:` attributes:
/// `tw_fmt!("{BADGE} px-2 {size} {item.class()}")` → `TwString`, like `format!`.
/// The literal classes are checked; each `{...}` must stand for whole classes
/// (separated by whitespace) and be a `TwClasses` value. String literals in an
/// argument's branches (`if full { "w-full" } else { "w-4" }`) are checked as
/// class lists. Conflicts between the literal and the parts, and between parts,
/// are checked where the classes are known at compile time, and at runtime in
/// debug builds.
#[proc_macro]
pub fn tw_fmt(input: TokenStream) -> TokenStream {
    let parser = |stream: syn::parse::ParseStream| -> syn::Result<(LitStr, Vec<FmtArg>)> {
        let lit = stream.parse()?;
        if stream.is_empty() {
            return Ok((lit, vec![]));
        }
        stream.parse::<Token![,]>()?;
        Ok((lit, Punctuated::<FmtArg, Token![,]>::parse_terminated(stream)?.into_iter().collect()))
    };
    let (lit, mut args) = match syn::parse::Parser::parse(parser, input) {
        Ok(x) => x,
        Err(e) => {
            return syn::Error::new(e.span(), format!("tw_fmt! takes a format string literal and arguments: {e}"))
                .to_compile_error()
                .into()
        }
    };
    let value = lit.value();
    let fail = |errors: proc_macro2::TokenStream| quote!({ #errors ::tailwind_typed::TwString::default() }).into();
    let parsed = match parse_format(&value) {
        Ok(p) => p,
        Err(d) => return fail(report(&lit, &value, &d)),
    };
    let manifest = match load_manifest(&lit) {
        Ok(m) => m,
        Err(e) => return fail(e),
    };
    if let Some(a) = args.iter().skip_while(|a| a.name.is_none()).find(|a| a.name.is_none()) {
        return syn::Error::new_spanned(&a.expr, "positional arguments must come before named ones")
            .to_compile_error()
            .into();
    }
    let literal = match check_literal(&manifest, &lit, &value, &parsed.checked) {
        Ok(keys) => keys,
        Err(errors) => return fail(errors),
    };

    // Explicit arguments: their string-literal branches become checked `Tw`s.
    let mut errors = proc_macro2::TokenStream::new();
    let mut arg_tails = Vec::new();
    for a in &mut args {
        arg_tails.push(tails(&manifest, &mut a.expr, &mut |d| errors.extend(d), None));
    }
    let positional: Vec<usize> = (0..args.len()).filter(|&i| args[i].name.is_none()).collect();

    let mut used = vec![false; args.len()];
    let mut parts: Vec<Part> = Vec::new();
    let mut lets: Vec<(syn::Ident, Expr)> = Vec::new();
    let mut next = 0;
    for ph in &parsed.placeholders {
        let inner = ph.inner.trim();
        let d = |message: String| Diagnostic { start: ph.start, end: ph.end, message };
        let arg_index = if inner.is_empty() {
            next += 1;
            Some(next - 1)
        } else if inner.bytes().all(|b| b.is_ascii_digit()) {
            Some(inner.parse::<usize>().unwrap_or(usize::MAX))
        } else {
            None
        };
        let arg = if let Some(i) = arg_index {
            match positional.get(i) {
                Some(&a) => Some((format!("argument {i}"), a)),
                None => {
                    return fail(report(&lit, &value, &d(format!("no argument for `{}`", &value[ph.start..ph.end]))))
                }
            }
        } else {
            args.iter().position(|a| a.name.as_ref().is_some_and(|n| n == inner)).map(|a| (inner.to_string(), a))
        };
        let part = match arg {
            Some((label, a)) => {
                let var = format_ident!("__tw_a{a}");
                if !std::mem::replace(&mut used[a], true) {
                    lets.push((var.clone(), args[a].expr.clone()));
                }
                Part { label, var, arg: Some(a), tails: arg_tails[a].clone(), bare: bare_const(&args[a].expr) }
            }
            None => {
                let mut e = match syn::parse_str::<Expr>(inner) {
                    Ok(e) => e,
                    Err(e) => return fail(report(&lit, &value, &d(format!("not a Rust expression: {e}")))),
                };
                let t = tails(&manifest, &mut e, &mut |d| errors.extend(d), Some(&lit));
                let var = format_ident!("__tw_v{}", parts.len());
                let bare = bare_const(&e);
                lets.push((var.clone(), e));
                Part { label: inner.to_string(), var, arg: None, tails: t, bare }
            }
        };
        parts.push(part);
    }
    if let Some(i) = used.iter().position(|u| !u) {
        return syn::Error::new_spanned(&args[i].expr, "argument never used in the tw_fmt! string")
            .to_compile_error()
            .into();
    }
    // Literal branches against the literal classes and each other: precise errors now.
    literal_tail_conflicts(&parts, &literal, &mut errors);
    if !errors.is_empty() {
        return fail(errors);
    }

    let track = track_manifest(&manifest);
    let span = lit.span();
    let (let_vars, let_exprs): (Vec<_>, Vec<_>) = lets.into_iter().unzip();
    let checks = conflict_checks(&parts, &literal, span);
    // The string: literal pieces (`{{` unescaped) and parts, in order.
    let pieces: Vec<String> = parsed.pieces.iter().map(|p| p.replace("{{", "{").replace("}}", "}")).collect();
    let (first, rest) = pieces.split_first().expect("one more piece than placeholders");
    let strs: Vec<_> = (0..parts.len()).map(|i| format_ident!("__tw_s{i}")).collect();
    let p = quote!(::tailwind_typed::__private);
    let lit_entries = literal.iter().map(|k| {
        let (class, key, reason) = (&k.class, k.key, conflict_reason(&k.props));
        quote!((#class, #key, #reason))
    });
    let part_entries = parts.iter().zip(&strs).map(|(part, s)| {
        let label = &part.label;
        let arg = part.arg.unwrap_or(usize::MAX);
        quote!((#label, #s.0, #s.1, #arg))
    });
    quote_spanned!(span=> {
        #track
        #(let #let_vars = &(#let_exprs);)*
        #checks
        #p::finish(&[#first #(, #strs.0, #rest)*], &[#(#lit_entries),*], &[#(#part_entries),*])
    })
    .into()
}

/// One `tw_fmt!` placeholder.
struct Part {
    /// How messages name it: `argument 0`, `size`, `item.class()`.
    label: String,
    /// The variable holding `&value` (shared by placeholders of one argument).
    var: syn::Ident,
    arg: Option<usize>,
    /// What the macro can see of the values it may take.
    tails: Vec<Tail>,
    /// The whole expression is a const path (`{BASE}`): its type adds nothing.
    bare: bool,
}

/// A value an expression can evaluate to, seen in its source.
#[derive(Clone)]
enum Tail {
    /// A string literal (or `tw!` literal), checked: its classes' keys.
    Lit(LitStr, Vec<ClassKey>),
    /// A const path (`W_FULL`, `styles::CARD`); `true` for `Self::X`/`T::X`.
    Const(syn::Path, bool),
}

fn bare_const(e: &Expr) -> bool {
    !matches!(known(e), Known::ByType)
}

/// The values `e` can take that are visible in its source: string literals and
/// `tw!` literals in tail position (an `if`/`match` branch, a block's last
/// expression, `Some(…)`, `.then_some(…)`, `.then(|| …)`) and const paths
/// there. String literals are checked and replaced by their `Tw`; an `if`
/// without `else` whose branch is one becomes `Option`al. Errors go to
/// `errors`, reported at the literal, or at `inline_in` for an expression
/// written inside the format string.
fn tails(
    m: &Manifest,
    e: &mut Expr,
    errors: &mut dyn FnMut(proc_macro2::TokenStream),
    inline_in: Option<&LitStr>,
) -> Vec<Tail> {
    let mut out = Vec::new();
    collect_tails(m, e, errors, inline_in, &mut out);
    out
}

fn collect_tails(
    m: &Manifest,
    e: &mut Expr,
    errors: &mut dyn FnMut(proc_macro2::TokenStream),
    inline_in: Option<&LitStr>,
    out: &mut Vec<Tail>,
) {
    match e {
        Expr::Lit(syn::ExprLit { lit: syn::Lit::Str(s), .. }) => {
            let s = s.clone();
            let value = s.value();
            let diagnostics = match parse_format(&value) {
                Err(d) => vec![d],
                Ok(f) if !f.placeholders.is_empty() => vec![Diagnostic {
                    start: f.placeholders[0].start,
                    end: f.placeholders[0].end,
                    message: "a class list in a tw_fmt! argument takes no placeholders; use tw! with consts".into(),
                }],
                Ok(_) => {
                    let c = check_classes(m, &value);
                    if c.diagnostics.is_empty() {
                        let classes = value.split_whitespace().collect::<Vec<_>>().join(" ");
                        let k = c.keys.iter().map(|k| k.key);
                        *e = syn::parse_quote_spanned!(s.span()=> ::tailwind_typed::Tw::__new(#classes, &[#(#k),*]));
                        out.push(Tail::Lit(s, c.keys));
                        return;
                    }
                    c.diagnostics
                }
            };
            errors(diagnostics.iter().map(|d| report_inline(&s, &value, d, inline_in)).collect());
        }
        Expr::Macro(mac) if mac.mac.path.segments.last().is_some_and(|s| s.ident == "tw") => {
            // Checked (and reported) by its own expansion; only its keys are needed here.
            if let Ok(s) = mac.mac.parse_body::<LitStr>() {
                let value = s.value();
                if parse_format(&value).is_ok_and(|f| f.placeholders.is_empty()) {
                    let c = check_classes(m, &value);
                    if c.diagnostics.is_empty() {
                        out.push(Tail::Lit(s, c.keys));
                    }
                }
            }
        }
        Expr::Path(_) => match known(e) {
            Known::Const(p) => out.push(Tail::Const(p.clone(), false)),
            Known::LocalConst(p) => out.push(Tail::Const(p.clone(), true)),
            Known::ByType => {}
        },
        Expr::If(i) => {
            let before = out.len();
            block_tail(m, &mut i.then_branch, errors, inline_in, out);
            match &mut i.else_branch {
                Some((_, els)) => collect_tails(m, els, errors, inline_in, out),
                // `if c { "w-full" }`: `Some` in the branch, `None` otherwise.
                None if out.len() > before => {
                    if let Some(syn::Stmt::Expr(tail, None)) = i.then_branch.stmts.last_mut() {
                        *tail = syn::parse_quote!(::core::option::Option::Some(#tail));
                        i.else_branch =
                            Some((Default::default(), Box::new(syn::parse_quote!({ ::core::option::Option::None }))));
                    }
                }
                None => {}
            }
        }
        Expr::Match(mt) => {
            for arm in &mut mt.arms {
                collect_tails(m, &mut arm.body, errors, inline_in, out);
            }
        }
        Expr::Block(b) => block_tail(m, &mut b.block, errors, inline_in, out),
        Expr::Paren(p) => collect_tails(m, &mut p.expr, errors, inline_in, out),
        Expr::Group(g) => collect_tails(m, &mut g.expr, errors, inline_in, out),
        Expr::Reference(r) => collect_tails(m, &mut r.expr, errors, inline_in, out),
        Expr::Call(c) if c.args.len() == 1 && matches!(&*c.func, Expr::Path(p) if p.path.is_ident("Some")) => {
            collect_tails(m, &mut c.args[0], errors, inline_in, out)
        }
        Expr::MethodCall(mc) if mc.args.len() == 1 && mc.method == "then_some" => {
            collect_tails(m, &mut mc.args[0], errors, inline_in, out)
        }
        Expr::MethodCall(mc) if mc.args.len() == 1 && mc.method == "then" => {
            if let Expr::Closure(c) = &mut mc.args[0] {
                collect_tails(m, &mut c.body, errors, inline_in, out)
            }
        }
        _ => {}
    }
}

fn block_tail(
    m: &Manifest,
    b: &mut syn::Block,
    errors: &mut dyn FnMut(proc_macro2::TokenStream),
    inline_in: Option<&LitStr>,
    out: &mut Vec<Tail>,
) {
    if let Some(syn::Stmt::Expr(tail, None)) = b.stmts.last_mut() {
        collect_tails(m, tail, errors, inline_in, out)
    }
}

/// Conflicts of the literal branches with the literal classes and with each
/// other's, reported at the branch.
fn literal_tail_conflicts(parts: &[Part], literal: &[ClassKey], errors: &mut proc_macro2::TokenStream) {
    let lits = |p: &Part| {
        p.tails
            .iter()
            .filter_map(|t| match t {
                Tail::Lit(s, keys) => Some((s.clone(), keys.clone())),
                Tail::Const(..) => None,
            })
            .collect::<Vec<_>>()
    };
    let mut reported = HashSet::new();
    for (i, part) in parts.iter().enumerate() {
        for (s, keys) in lits(part) {
            for k in &keys {
                if let Some(l) = literal.iter().find(|l| l.key == k.key) {
                    let msg = format!(
                        "`{}` conflicts with `{}` in the tw_fmt! string: {}",
                        k.class,
                        l.class,
                        conflict_reason(&k.props)
                    );
                    if reported.insert(msg.clone()) {
                        errors.extend(syn::Error::new(s.span(), msg).to_compile_error());
                    }
                }
            }
            for other in &parts[i + 1..] {
                if part.arg.is_some() && part.arg == other.arg {
                    continue;
                }
                for (_, other_keys) in lits(other) {
                    for k in &keys {
                        if let Some(o) = other_keys.iter().find(|o| o.key == k.key) {
                            let msg = format!(
                                "`{}` conflicts with `{}` in `{{{}}}`: {}",
                                k.class,
                                o.class,
                                other.label,
                                conflict_reason(&k.props)
                            );
                            if reported.insert(msg.clone()) {
                                errors.extend(syn::Error::new(s.span(), msg).to_compile_error());
                            }
                        }
                    }
                }
            }
        }
    }
}

/// How a part's classes can be known at compile time.
enum Known<'a> {
    /// `{BASE}`, `{styles::CARD}`: a `const`, read by value in a `const` item,
    /// which `cargo check` evaluates.
    Const(&'a syn::Path),
    /// `{Self::CARD}`, `{T::CLS}`: a `const` a `const` item can't name, read
    /// by value in an inline `const` block (evaluated by `cargo build`).
    LocalConst(&'a syn::Path),
    /// Anything else: by its type (`TwVariant` enums), in a generic fn's
    /// inline `const`, evaluated when the fn is instantiated (`cargo build`).
    ByType,
}

/// A path ending in an UPPER_CASE name is a `const` by Rust convention. Such a
/// const must be a `Tw` or a `TwVariant` (they have `__tw_keys`).
fn known(e: &Expr) -> Known<'_> {
    let Expr::Path(p) = e else { return Known::ByType };
    let (Some(first), Some(last)) = (p.path.segments.first(), p.path.segments.last()) else { return Known::ByType };
    let name = last.ident.to_string();
    let upper = name.chars().any(|c| c.is_ascii_uppercase())
        && name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
    if p.qself.is_some() || !upper || !last.arguments.is_empty() {
        return Known::ByType;
    }
    // `Self::X`, or `T::X` with a one-letter generic parameter
    let first = first.ident.to_string();
    let local = p.path.segments.len() > 1
        && (first == "Self" || (first.len() == 1 && first.chars().all(|c| c.is_ascii_uppercase())));
    if local {
        Known::LocalConst(&p.path)
    } else {
        Known::Const(&p.path)
    }
}

/// Where a check can run: a `const` item (`cargo check`), an inline `const`
/// block, or a generic fn's inline `const` (both `cargo build`).
#[derive(Clone, Copy, PartialEq)]
enum Where {
    Item,
    Block,
    Fn,
}

/// Compile-time conflict checks: the literal classes against each part, and
/// the parts against each other. A part has up to two views: the values its
/// source shows (literal branches, consts) and the values its type can hold
/// (`TwVariant` enums). Each view's classes are a list of alternatives
/// (`&[&[u64]]`: one per value); one check per pair reports the first conflict.
/// Binds `__tw_s{i}` to each part's `(classes, keys)`.
fn conflict_checks(parts: &[Part], literal: &[ClassKey], span: Span) -> proc_macro2::TokenStream {
    if parts.is_empty() {
        return quote!();
    }
    let n = parts.len();
    let p = quote!(::tailwind_typed::__private);
    let tys: Vec<_> = (0..parts.len()).map(|i| format_ident!("__TwT{i}")).collect();
    // (part index, where, alternatives, how messages describe it)
    let mut views: Vec<(usize, Where, proc_macro2::TokenStream, String)> = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        let label = format!("{{{}}}", part.label);
        let alts: Vec<proc_macro2::TokenStream> = part
            .tails
            .iter()
            .map(|t| match t {
                Tail::Lit(_, keys) => {
                    let k = keys.iter().map(|k| k.key);
                    quote!(&[#(#k),*])
                }
                Tail::Const(path, _) => quote_spanned!(span=> #path.__tw_keys()),
            })
            .collect();
        if !alts.is_empty() {
            let local = part.tails.iter().any(|t| matches!(t, Tail::Const(_, true)));
            let how = if part.bare { format!("a class in `{label}`") } else { format!("a class `{label}` can hold") };
            views.push((i, if local { Where::Block } else { Where::Item }, quote!(&[#(#alts),*]), how));
        }
        if !part.bare {
            let ty = &tys[i];
            views.push((
                i,
                Where::Fn,
                quote_spanned!(span=> #p::alts(#ty::__TW_ALTS)),
                format!("a class `{label}` can hold"),
            ));
        }
    }
    let keys: Vec<u64> = literal.iter().map(|k| k.key).collect();
    let (mut in_item, mut in_block, mut in_fn) = (Vec::new(), Vec::new(), Vec::new());
    let mut place = |a: Where, b: Where, check: proc_macro2::TokenStream| match (a, b) {
        (Where::Item, Where::Item) => in_item.push(check),
        // A local const can't be named in the generic fn: such a pair isn't checked.
        (Where::Fn, Where::Block) | (Where::Block, Where::Fn) => {}
        (Where::Fn, _) | (_, Where::Fn) => in_fn.push(check),
        _ => in_block.push(check),
    };
    for (n, (i, w, alts, how)) in views.iter().enumerate() {
        if !keys.is_empty() {
            let msgs =
                literal.iter().map(|k| format!("`{}` conflicts with {how}: {}", k.class, conflict_reason(&k.props)));
            place(
                *w,
                Where::Item,
                quote_spanned!(span=> if let Some(i) = #p::first_hit(#alts, &[#(#keys),*]) { panic!("{}", [#(#msgs),*][i]) }),
            );
        }
        for (j, w2, alts2, _) in views.iter().skip(n + 1) {
            let (a, b) = (&parts[*i], &parts[*j]);
            if i == j || (a.arg.is_some() && a.arg == b.arg) {
                continue;
            }
            let msg = format!(
                "`{{{}}}` and `{{{}}}` contain conflicting classes (same properties); which one wins depends on stylesheet order",
                a.label, b.label
            );
            place(*w, *w2, quote_spanned!(span=> if #p::intersect(#alts, #alts2) { panic!("{}", #msg) }));
        }
    }
    let item = (!in_item.is_empty()).then(|| quote_spanned!(span=> const _: () = { #(#in_item)* };));
    let block = (!in_block.is_empty()).then(|| quote_spanned!(span=> const { #(#in_block)* };));
    let vars = parts.iter().map(|p| &p.var);
    let args: Vec<_> = (0..parts.len()).map(|i| format_ident!("__tw_p{i}")).collect();
    let strs: Vec<_> = (0..parts.len()).map(|i| format_ident!("__tw_s{i}")).collect();
    // Also enforces `TwClasses` on every part, and reads each part's classes
    // (inside, where the bound holds, so a wrong type is one error, not two).
    quote_spanned!(span=>
        #item
        #block
        #[allow(non_snake_case)]
        fn __tw_check<'a, #(#tys: ?Sized + #p::TwClasses),*>(#(#args: &'a #tys),*) -> [(&'a str, &'a [u64]); #n] {
            #(const { #in_fn };)*
            [#(#p::TwClasses::__tw_part(#args)),*]
        }
        let [#(#strs),*] = __tw_check(#(#vars),*);
    )
}

/// `#[derive(TwVariant)]` on a unit-only enum, one `#[tw("…")]` per variant:
/// checks each literal and implements `TwClasses` plus `.tw() -> Tw`.
#[proc_macro_derive(TwVariant, attributes(tw))]
pub fn derive_tw_variant(input: TokenStream) -> TokenStream {
    let input = syn::parse_macro_input!(input as syn::DeriveInput);
    let syn::Data::Enum(data) = &input.data else {
        return syn::Error::new_spanned(&input.ident, "TwVariant needs an enum with one #[tw(\"…\")] per variant")
            .to_compile_error()
            .into();
    };
    let manifest = match load_manifest(&input.ident) {
        Ok(m) => m,
        Err(e) => return e.into(),
    };
    let mut errors = proc_macro2::TokenStream::new();
    let mut arms = Vec::new();
    let mut alts = Vec::new();
    for v in &data.variants {
        if !matches!(v.fields, syn::Fields::Unit) {
            errors
                .extend(syn::Error::new_spanned(&v.fields, "TwVariant supports unit variants only").to_compile_error());
            continue;
        }
        let attrs: Vec<_> = v.attrs.iter().filter(|a| a.path().is_ident("tw")).collect();
        let lit = match attrs.as_slice() {
            [a] => match a.parse_args::<LitStr>() {
                Ok(l) => l,
                Err(e) => {
                    errors.extend(syn::Error::new(e.span(), "expected #[tw(\"classes\")]").to_compile_error());
                    continue;
                }
            },
            _ => {
                errors.extend(
                    syn::Error::new_spanned(&v.ident, "each TwVariant variant needs exactly one #[tw(\"…\")]")
                        .to_compile_error(),
                );
                continue;
            }
        };
        match tw_value(&manifest, &lit) {
            Ok(tw) => {
                let ident = &v.ident;
                arms.push(quote!(Self::#ident => #tw));
                alts.push(quote!(Self::#ident.__tw_keys()));
            }
            Err(e) => errors.extend(e),
        }
    }
    if !errors.is_empty() {
        return errors.into();
    }
    let name = &input.ident;
    let (impl_g, ty_g, where_g) = input.generics.split_for_impl();
    let track = track_manifest(&manifest);
    quote! {
        const _: () = { #track };
        impl #impl_g #name #ty_g #where_g {
            /// This variant's classes.
            pub const fn tw(&self) -> ::tailwind_typed::Tw {
                match self { #(#arms,)* }
            }
            #[doc(hidden)]
            pub const fn __tw_keys(&self) -> &'static [u64] {
                self.tw().__tw_keys()
            }
            #[doc(hidden)]
            pub const fn __tw_str(&self) -> &'static str {
                self.tw().as_str()
            }
        }
        impl #impl_g ::tailwind_typed::TwClasses for #name #ty_g #where_g {
            const __TW_ALTS: ::core::option::Option<&'static [&'static [u64]]> =
                ::core::option::Option::Some(&[#(#alts),*]);
            fn tw_str(&self) -> &str {
                self.tw().as_str()
            }
            fn __tw_rt_keys(&self) -> &[u64] {
                self.tw().__tw_keys()
            }
        }
    }
    .into()
}

/// Checks `checked` (byte-aligned with `value`): the accepted classes' conflict
/// keys, or the errors.
fn check_literal(
    m: &Manifest,
    lit: &LitStr,
    value: &str,
    checked: &str,
) -> Result<Vec<ClassKey>, proc_macro2::TokenStream> {
    let c = check_classes(m, checked);
    if c.diagnostics.is_empty() {
        Ok(c.keys)
    } else {
        Err(c.diagnostics.iter().map(|d| report(lit, value, d)).collect())
    }
}

/// An item that makes cargo rebuild the crate when the manifest or one of its
/// inputs changes, emitted once per crate (it costs compile time: rustc reads
/// the files). include_bytes! in an unused fn: cargo tracks the file, but a
/// non-generic fn body isn't encoded in the rlib and is never linked, so the
/// bytes reach neither the rlib nor the binary. (A `const _` put them into
/// rlib metadata.)
fn track_manifest(m: &Loaded) -> proc_macro2::TokenStream {
    static TRACKED: Mutex<Option<HashSet<(String, PathBuf)>>> = Mutex::new(None);
    let krate = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default()
        + &std::env::var("CARGO_CRATE_NAME").unwrap_or_default();
    let mut tracked = TRACKED.lock().unwrap_or_else(|e| e.into_inner());
    if !tracked.get_or_insert_with(HashSet::new).insert((krate, m.path.clone())) {
        return quote!();
    }
    let dir = m.path.parent().map(PathBuf::from).unwrap_or_default();
    // Inputs that don't exist (a legacy stylesheet not built yet) can't be included.
    let paths = std::iter::once(m.path.clone())
        .chain(m.inputs.keys().map(|rel| dir.join(rel)).filter(|p| p.is_file()))
        .map(|p| p.to_string_lossy().into_owned());
    quote! {
        #[allow(dead_code)]
        fn __tailwind_typed_manifest() {
            #(let _ = include_bytes!(#paths);)*
        }
    }
}

/// An error pointing at the offending class. Stable Rust can't point inside a
/// string literal, so the message repeats the literal with the class underlined.
fn report(lit: &LitStr, value: &str, d: &Diagnostic) -> proc_macro2::TokenStream {
    let span = lit.token().subspan(d.start + 1..d.end + 1).filter(|_| lit.token().to_string() == format!("{value:?}"));
    let message = match span {
        Some(_) => d.message.clone(),
        None if value.contains('\n') => format!("{}\n  in class `{}`", d.message, &value[d.start..d.end]),
        None => {
            let pad = value[..d.start].chars().count();
            let width = value[d.start..d.end].chars().count().max(1);
            format!("{}\n  |  {value}\n  |  {}{}", d.message, " ".repeat(pad), "^".repeat(width))
        }
    };
    syn::Error::new(span.unwrap_or_else(|| lit.span()), message).to_compile_error()
}

/// [`report`] for a literal inside an expression written in the format string
/// (`{if full { "w-full" } else { "" }}`): its span is meaningless, so the error
/// points at the format string and names the literal.
fn report_inline(lit: &LitStr, value: &str, d: &Diagnostic, inline_in: Option<&LitStr>) -> proc_macro2::TokenStream {
    match inline_in {
        None => report(lit, value, d),
        Some(outer) => {
            syn::Error::new(outer.span(), format!("{}\n  in the class list {value:?} inside a placeholder", d.message))
                .to_compile_error()
        }
    }
}

/// The manifest and where it was read from.
struct Loaded {
    path: PathBuf,
    manifest: Arc<Manifest>,
}

impl std::ops::Deref for Loaded {
    type Target = Manifest;
    fn deref(&self) -> &Manifest {
        &self.manifest
    }
}

/// The manifest, parsed once per compiler process and re-read if it changed.
/// A manifest whose inputs changed since it was generated is an error: its
/// answers may be wrong. Errors are reported at `at`.
fn load_manifest(at: &impl ToTokens) -> Result<Loaded, proc_macro2::TokenStream> {
    type Cached = (PathBuf, SystemTime, Arc<Manifest>, Vec<String>);
    static CACHE: Mutex<Option<Cached>> = Mutex::new(None);
    let load = || -> Result<Loaded, String> {
        let path = find_manifest()?;
        let mtime =
            std::fs::metadata(&path).and_then(|m| m.modified()).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        let (manifest, stale) = match cache.as_ref() {
            Some((p, t, m, stale)) if *p == path && *t == mtime => (m.clone(), stale.clone()),
            _ => {
                let json = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
                let manifest = Arc::new(Manifest::from_json(&json).map_err(|e| format!("{}: {e}", path.display()))?);
                let dir = path.parent().map(PathBuf::from).unwrap_or_default();
                let stale: Vec<String> = manifest.stale_inputs(&dir).into_iter().map(str::to_string).collect();
                *cache = Some((path.clone(), mtime, manifest.clone(), stale.clone()));
                (manifest, stale)
            }
        };
        if !stale.is_empty() {
            return Err(format!(
                "{} is stale: {} changed since it was generated; regenerate it with `cargo tw manifest`",
                path.display(),
                stale.join(", ")
            ));
        }
        Ok(Loaded { path, manifest })
    };
    load().map_err(|e| syn::Error::new_spanned(at, e).to_compile_error())
}

/// `$TAILWIND_TYPED_MANIFEST` (relative to the crate being compiled), else the
/// nearest `tw-manifest.json` in the crate's directory or one of its parents.
fn find_manifest() -> Result<PathBuf, String> {
    let crate_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").map_err(|_| "CARGO_MANIFEST_DIR is not set")?);
    if let Ok(p) = std::env::var(MANIFEST_ENV) {
        let p = crate_dir.join(p);
        return if p.is_file() { Ok(p) } else { Err(format!("{MANIFEST_ENV}={} does not exist", p.display())) };
    }
    crate_dir.ancestors().map(|d| d.join(MANIFEST_FILE)).find(|p| p.is_file()).ok_or_else(|| {
        format!(
            "no {MANIFEST_FILE} found in {} or its parents; generate one with `cargo tw manifest` or set {MANIFEST_ENV}",
            crate_dir.display()
        )
    })
}
