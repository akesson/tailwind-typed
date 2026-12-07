//! `tw!`, `tw_fmt!`, `#[derive(TwVariant)]`, `tw_px!` and `tw_rem!`: see the
//! `tailwind-typed` crate.

use proc_macro::TokenStream;

use proc_macro2::Span;
use quote::{format_ident, quote, quote_spanned, ToTokens};
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
use syn::punctuated::Punctuated;
use syn::{Expr, LitStr, Token};
use tailwind_typed_core::format::parse_format;
use tailwind_typed_core::{check_classes_in, conflict_reason, Checked, ClassKey, Diagnostic, Manifest, MANIFEST_FILE};

const MANIFEST_ENV: &str = "TAILWIND_TYPED_MANIFEST";
/// Set (to anything but `0`): the manifest's legacy collisions are not errors.
/// The way out when the legacy stylesheet is written by a build that needs a
/// crate compiled which collides with a rule that the stylesheet on disk
/// still has: build with it, then regenerate the manifest.
const SKIP_COLLISIONS_ENV: &str = "TAILWIND_TYPED_SKIP_COLLISIONS";

/// A checked class list: `tw!("flex gap-2")` → `tailwind_typed::Tw`. `{CONST}`
/// placeholders name other `Tw` consts: `tw!("{BASE} p-4")`. See the
/// `tailwind-typed` crate.
#[proc_macro]
pub fn tw(input: TokenStream) -> TokenStream {
    let lit = match syn::parse::Parser::parse(tw_literal, input) {
        Ok(l) => l,
        Err(e) => {
            return syn::Error::new(e.span(), "tw! takes one string literal: tw!(\"flex gap-2\")")
                .to_compile_error()
                .into()
        }
    };
    let manifest = match load_manifest(&lit) {
        Ok(m) => m,
        Err(e) => return quote!({ #e ::tailwind_typed::Tw::__new("", &[]) }).into(),
    };
    let track = track_manifest(&manifest);
    match tw_value(&manifest, &lit) {
        Ok(value) => quote!({ #track #value }).into(),
        Err(errors) => quote!({ #errors ::tailwind_typed::Tw::__new("", &[]) }).into(),
    }
}

/// `tw!`'s argument: one string literal, optionally followed by a comma.
fn tw_literal(stream: syn::parse::ParseStream) -> syn::Result<LitStr> {
    let lit = stream.parse()?;
    if !stream.is_empty() {
        stream.parse::<Token![,]>()?;
    }
    Ok(lit)
}

/// The `Tw` expression for a `tw!`/`#[tw]` literal: `Tw::__new("classes", &[keys])`,
/// or, with `{CONST}` placeholders, consts that join the parts at compile time.
fn tw_value(m: &Loaded, lit: &LitStr) -> Result<proc_macro2::TokenStream, proc_macro2::TokenStream> {
    let value = lit.value();
    let parsed = parse_format(&value).map_err(|d| report(lit, &value, &d))?;
    let keys = check_literal(m, lit, &value, &parsed.checked)?;
    let key_values = key_slice(&keys);
    if parsed.placeholders.is_empty() {
        let classes = collapse(&value);
        return Ok(quote!(::tailwind_typed::Tw::__new(#classes, #key_values)));
    }
    let mut parts = Vec::new();
    let mut errors = proc_macro2::TokenStream::new();
    for ph in &parsed.placeholders {
        let d = |message: &str| Diagnostic { start: ph.start, end: ph.end, message: message.into() };
        let label = ph.inner.trim();
        match syn::parse_str::<Expr>(label) {
            Ok(e) => match known(&e) {
                // `{Button::BASE}` on a concrete type works in a `const` item too.
                Known::Const(path) | Known::LocalConst(path) if !self_or_generic(path) => parts.push(Part {
                    label: label.to_string(),
                    var: format_ident!("__tw_unused"),
                    src: parts.len(),
                    tails: vec![Tail::Const(path.clone(), false)],
                    bare: true,
                }),
                Known::Const(_) | Known::LocalConst(_) => errors.extend(report(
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
    let paths: Vec<&syn::Path> = parts
        .iter()
        .map(|part| match &part.tails[0] {
            Tail::Const(path, _) => path,
            Tail::Lit(..) => unreachable!("tw! parts are consts"),
        })
        .collect();
    // The literal runs between placeholders, collapsed, interleaved with the consts' strings.
    // The keys go in the same order, so that equal classes have equal keys
    // (`Tw`'s `==` compares both): a literal's classes are distinct, so a
    // key's class says which run it is of.
    let run_keys = |run: &str| {
        let of_run: Vec<ClassKey> =
            keys.iter().filter(|k| run.split_whitespace().any(|c| c == k.class)).cloned().collect();
        key_slice(&of_run)
    };
    let (mut strs, mut sets) = (Vec::new(), Vec::new());
    let mut at = 0;
    for (ph, path) in parsed.placeholders.iter().zip(&paths) {
        let run = collapse(&parsed.checked[at..ph.start]);
        sets.push(run_keys(&run));
        sets.push(quote_spanned!(span=> #path.__tw_keys()));
        strs.push(quote!(#run));
        strs.push(quote_spanned!(span=> #path.__tw_str()));
        at = ph.end;
    }
    let run = collapse(&parsed.checked[at..]);
    sets.push(run_keys(&run));
    strs.push(quote!(#run));
    // All parts are consts: every check runs in the `const` item.
    let [checks, ..] = check_buckets(&parts, &keys, span);
    Ok(quote_spanned!(span=> {
        const __TW_PARTS: &[&str] = &[#(#strs),*];
        const __TW_LEN: usize = #p::joined_len(__TW_PARTS);
        const __TW_BYTES: [u8; __TW_LEN] = #p::join::<__TW_LEN>(__TW_PARTS);
        const __TW_STR: &str = #p::utf8(&__TW_BYTES);
        const __TW_SETS: &[&[#p::Key]] = &[#(#sets),*];
        const __TW_KLEN: usize = #p::keys_len(__TW_SETS);
        const __TW_KEYS: [#p::Key; __TW_KLEN] = #p::join_keys::<__TW_KLEN>(__TW_SETS);
        const _: () = { #(#checks)* };
        ::tailwind_typed::Tw::__new(__TW_STR, &__TW_KEYS)
    }))
}

/// Classes separated by single spaces, as a `Tw` holds them.
fn collapse(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A class's `tailwind_typed::__private::Key`: `(conflict key, class id)`.
fn key(k: &ClassKey) -> proc_macro2::TokenStream {
    let (key, id) = (k.key, tailwind_typed_core::fnv1a(k.class.as_bytes()));
    quote!((#key, #id))
}

/// `&[Key, …]` for `keys`.
fn key_slice(keys: &[ClassKey]) -> proc_macro2::TokenStream {
    let keys = keys.iter().map(key);
    quote!(&[#(#keys),*])
}

/// Equal conflict keys, different classes: the same class twice is no conflict
/// (same rule as `__private::conflicts`).
fn conflicts(a: &ClassKey, b: &ClassKey) -> bool {
    a.key == b.key && a.class != b.class
}

/// A custom property's length in px, as a number: with `--space-400: 1rem`,
/// `tw_px!("--space-400")` is `16.0`. See the `tailwind-typed` crate.
#[proc_macro]
pub fn tw_px(input: TokenStream) -> TokenStream {
    length("tw_px!", 1.0, input)
}

/// A custom property's length in rem, as a number: with `--space-400: 1rem`,
/// `tw_rem!("--space-400")` is `1.0`. See the `tailwind-typed` crate.
#[proc_macro]
pub fn tw_rem(input: TokenStream) -> TokenStream {
    length("tw_rem!", tailwind_typed_core::length::REM_PX, input)
}

/// `tw_px!` and `tw_rem!`: the length in units of `unit_px` px, as a float
/// literal without a suffix, so that it is an `f32` where one is asked for.
fn length(name: &str, unit_px: f64, input: TokenStream) -> TokenStream {
    let lit = match syn::parse::Parser::parse(tw_literal, input) {
        Ok(l) => l,
        Err(e) => {
            return syn::Error::new(
                e.span(),
                format!("{name} takes the name of a custom property: {name}(\"--space-400\")"),
            )
            .to_compile_error()
            .into()
        }
    };
    // The value where there is an error: a number, so that the error is the only one.
    let manifest = match load_manifest(&lit) {
        Ok(m) => m,
        Err(e) => return quote!({ #e 0.0 }).into(),
    };
    let track = track_manifest(&manifest);
    let value = lit.value();
    match tailwind_typed_core::length::var_px_in(&manifest.projects(), value.trim()) {
        Ok(px) => {
            let length = px / unit_px;
            // A literal has no sign.
            let minus = (length < 0.0).then(|| quote!(-));
            let abs = proc_macro2::Literal::f64_unsuffixed(length.abs());
            quote!({ #track #minus #abs }).into()
        }
        Err(message) => {
            let error = report(&lit, &value, &Diagnostic { start: 0, end: value.len(), message });
            quote!({ #error 0.0 }).into()
        }
    }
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
    let arg_tails: Vec<Vec<Tail>> = args.iter_mut().map(|a| tails(&manifest, &mut a.expr, &mut errors, None)).collect();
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
                Part { label, var, src: a, tails: arg_tails[a].clone(), bare: bare_const(&args[a].expr) }
            }
            None => {
                let mut e = match syn::parse_str::<Expr>(inner) {
                    Ok(e) => e,
                    Err(e) => return fail(report(&lit, &value, &d(format!("not a Rust expression: {e}")))),
                };
                let tails = tails(&manifest, &mut e, &mut errors, Some(&lit));
                let var = format_ident!("__tw_v{}", parts.len());
                let bare = bare_const(&e);
                lets.push((var.clone(), e));
                // Inline placeholders are sources of their own, numbered after the arguments.
                Part { label: inner.to_string(), var, src: args.len() + parts.len(), tails, bare }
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
    let (check_items, checks) = conflict_checks(&parts, &literal, span);
    // The string: literal pieces and parts, in order. Braces stay as written
    // (`{{` too), so the classes are the ones Tailwind finds in the source.
    let (first, rest) = parsed.pieces.split_first().expect("one more piece than placeholders");
    let strs: Vec<_> = parts.iter().map(|part| source_part(part.src)).collect();
    let p = quote!(::tailwind_typed::__private);
    let lit_entries = literal.iter().map(|k| {
        let (class, key, reason) = (&k.class, key(k), conflict_reason(&k.props));
        quote!((#class, #key, #reason))
    });
    let part_entries = parts.iter().zip(&strs).map(|(part, s)| {
        let (label, src) = (&part.label, part.src);
        quote!((#label, &*#s.0, &*#s.1, #src))
    });
    // Release builds only join: the runtime check and its tables are debug-only.
    quote_spanned!(span=> {
        #track
        #check_items
        #(let #let_vars = &(#let_exprs);)*
        #checks
        let __tw_pieces: &[&str] = &[#first #(, &*#strs.0, #rest)*];
        #[cfg(debug_assertions)]
        let __tw_out = #p::finish(__tw_pieces, &[#(#lit_entries),*], &[#(#part_entries),*]);
        #[cfg(not(debug_assertions))]
        let __tw_out = #p::concat(__tw_pieces);
        __tw_out
    })
    .into()
}

/// One `tw_fmt!` placeholder (or `tw!` const).
struct Part {
    /// How messages name it: `argument 0`, `size`, `item.class()`.
    label: String,
    /// The variable holding `&value` (shared by placeholders of one argument).
    var: syn::Ident,
    /// Which argument or inline expression it reads: placeholders with the
    /// same source (`{0} … {0}`) repeat it on purpose and aren't checked
    /// against each other.
    src: usize,
    /// What the macro can see of the values it may take.
    tails: Vec<Tail>,
    /// The whole expression is a const path (`{BASE}`): its type adds nothing.
    bare: bool,
}

impl Part {
    /// Its string-literal branches and their classes.
    fn lits(&self) -> impl Iterator<Item = (&LitStr, &[ClassKey])> {
        self.tails.iter().filter_map(|t| match t {
            Tail::Lit(s, keys) => Some((s, keys.as_slice())),
            Tail::Const(..) => None,
        })
    }
}

/// A value an expression can evaluate to, seen in its source.
#[derive(Clone)]
enum Tail {
    /// A string literal (or `tw!` literal), checked: its classes' keys.
    Lit(LitStr, Vec<ClassKey>),
    /// A const path (`W_FULL`, `styles::CARD`); `true` for a type's const
    /// (`Self::X`, `T::X`, `Item::X`): see [`Known::LocalConst`].
    Const(syn::Path, bool),
}

fn bare_const(e: &Expr) -> bool {
    !matches!(known(e), Known::ByType)
}

/// The values `e` can take that are visible in its source (see
/// `tailwind_typed_core::tails`): string literals and `tw!` literals, and
/// const paths. String literals are checked and replaced by their `Tw`. Errors
/// go to `errors`, reported at the literal, or at `inline_in` for an
/// expression written inside the format string.
fn tails(m: &Loaded, e: &mut Expr, errors: &mut proc_macro2::TokenStream, inline_in: Option<&LitStr>) -> Vec<Tail> {
    let mut out = Vec::new();
    tailwind_typed_core::tails::visit(e, &mut |e| match e {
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
                    let c = m.check(&value);
                    if c.diagnostics.is_empty() {
                        let classes = collapse(&value);
                        let k = key_slice(&c.keys);
                        *e = syn::parse_quote_spanned!(s.span()=> ::tailwind_typed::Tw::__new(#classes, #k));
                        out.push(Tail::Lit(s, c.keys));
                        return;
                    }
                    c.diagnostics
                }
            };
            errors.extend(diagnostics.iter().map(|d| report_inline(&s, &value, d, inline_in)));
        }
        Expr::Macro(mac) if mac.mac.path.segments.last().is_some_and(|s| s.ident == "tw") => {
            // Checked (and reported) by its own expansion; only its keys are needed here.
            if let Ok(s) = mac.mac.parse_body_with(tw_literal) {
                let value = s.value();
                if parse_format(&value).is_ok_and(|f| f.placeholders.is_empty()) {
                    let c = m.check(&value);
                    if c.diagnostics.is_empty() {
                        out.push(Tail::Lit(s, c.keys));
                    }
                }
            }
        }
        _ => match known(e) {
            Known::Const(p) => out.push(Tail::Const(p.clone(), false)),
            Known::LocalConst(p) => out.push(Tail::Const(p.clone(), true)),
            Known::ByType => {}
        },
    });
    out
}

/// Conflicts of the literal branches with the literal classes and with each
/// other's, reported at the branch.
fn literal_tail_conflicts(parts: &[Part], literal: &[ClassKey], errors: &mut proc_macro2::TokenStream) {
    let mut reported = HashSet::new();
    let mut emit = |s: &LitStr, msg: String| {
        if reported.insert(msg.clone()) {
            errors.extend(syn::Error::new(s.span(), msg).to_compile_error());
        }
    };
    for (i, part) in parts.iter().enumerate() {
        for (s, keys) in part.lits() {
            for k in keys {
                let reason = conflict_reason(&k.props);
                if let Some(l) = literal.iter().find(|l| conflicts(l, k)) {
                    emit(s, format!("`{}` conflicts with `{}` in the tw_fmt! string: {reason}", k.class, l.class));
                }
                for other in parts[i + 1..].iter().filter(|o| o.src != part.src) {
                    if let Some(o) = other.lits().flat_map(|(_, ks)| ks).find(|o| conflicts(o, k)) {
                        emit(
                            s,
                            format!("`{}` conflicts with `{}` in `{{{}}}`: {reason}", k.class, o.class, other.label),
                        );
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
    /// `{Self::CARD}`, `{T::CLS}`, `{Item::CLS}`, `{Button::BASE}`: a type's
    /// `const`, which a `const` item can't name when the type is `Self` or a
    /// generic parameter, read by value in an inline `const` block (evaluated
    /// by `cargo build`).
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
    // `Self::X`, `T::X`, `Item::X`: a type's const, maybe a generic parameter's.
    // (`Button::X` too: the macro can't tell a type from a generic parameter.)
    let local = p.path.segments.len() > 1 && first.ident.to_string().starts_with(|c: char| c.is_ascii_uppercase());
    if local {
        Known::LocalConst(&p.path)
    } else {
        Known::Const(&p.path)
    }
}

/// `Self::X`, or `T::X` with a one-letter (so likely generic) type: a `const`
/// item can't name it, so `tw!` rejects it with a clear error.
fn self_or_generic(path: &syn::Path) -> bool {
    let first = path.segments[0].ident.to_string();
    path.segments.len() > 1 && (first == "Self" || (first.len() == 1 && first.chars().all(|c| c.is_ascii_uppercase())))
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
/// (`&[&[Key]]`: one per value); one check per pair reports the first conflict.
/// Binds `__tw_s{src}` to each source's `(classes, keys)`, read once even
/// when placeholders repeat it (`{0} … {0}`).
///
/// Returns the items and the statements apart: the items go before the
/// expansion's first `let` (`clippy::items_after_statements` at every call
/// otherwise), the statements after the `let`s they read.
fn conflict_checks(
    parts: &[Part],
    literal: &[ClassKey],
    span: Span,
) -> (proc_macro2::TokenStream, proc_macro2::TokenStream) {
    if parts.is_empty() {
        return (quote!(), quote!());
    }
    let p = quote!(::tailwind_typed::__private);
    let [in_item, in_block, in_fn] = check_buckets(parts, literal, span);
    let item = (!in_item.is_empty()).then(|| quote_spanned!(span=> const _: () = { #(#in_item)* };));
    let block = (!in_block.is_empty()).then(|| quote_spanned!(span=> const { #(#in_block)* };));
    // One argument per source: placeholders that repeat one share it.
    let mut seen = HashSet::new();
    let sources: Vec<&Part> = parts.iter().filter(|part| seen.insert(part.src)).collect();
    let m = sources.len();
    let tys: Vec<_> = sources.iter().map(|s| type_param(s.src)).collect();
    let args: Vec<_> = sources.iter().map(|s| format_ident!("__tw_p{}", s.src)).collect();
    let vars = sources.iter().map(|s| &s.var);
    let strs = sources.iter().map(|s| source_part(s.src));
    // Also enforces `TwClasses` on every part, and reads each source's classes
    // (inside, where the bound holds, so a wrong type is one error, not two).
    // One argument per source is more than `clippy::too_many_arguments` takes
    // from the eighth on: a limit for functions that people call.
    let items = quote_spanned!(span=>
        #item
        #[allow(non_snake_case, clippy::too_many_arguments)]
        fn __tw_check<'a, #(#tys: ?Sized + #p::TwClasses),*>(#(#args: &'a #tys),*) -> [(#p::Cow<'a, str>, #p::Cow<'a, [#p::Key]>); #m] {
            #(const { #in_fn };)*
            [#(#p::part(#args)),*]
        }
    );
    let statements = quote_spanned!(span=>
        #block
        let [#(#strs),*] = __tw_check(#(#vars),*);
    );
    (items, statements)
}

/// The variable holding a source's `(classes, keys)` in a `tw_fmt!` expansion.
fn source_part(src: usize) -> syn::Ident {
    format_ident!("__tw_s{src}")
}

/// A source's type parameter in `__tw_check`.
fn type_param(src: usize) -> syn::Ident {
    format_ident!("__TwT{src}")
}

/// The checks for [`conflict_checks`] by where they run: a `const` item, an
/// inline `const` block, the generic fn (its type parameters are [`type_param`]s).
fn check_buckets(parts: &[Part], literal: &[ClassKey], span: Span) -> [Vec<proc_macro2::TokenStream>; 3] {
    let p = quote!(::tailwind_typed::__private);
    // (part index, where, alternatives, how messages describe it)
    let mut views: Vec<(usize, Where, proc_macro2::TokenStream, String)> = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        let label = format!("{{{}}}", part.label);
        let alts: Vec<proc_macro2::TokenStream> = part
            .tails
            .iter()
            .map(|t| match t {
                Tail::Lit(_, keys) => key_slice(keys),
                Tail::Const(path, _) => quote_spanned!(span=> { #p::const_part(&#path); #path.__tw_keys() }),
            })
            .collect();
        if !alts.is_empty() {
            let local = part.tails.iter().any(|t| matches!(t, Tail::Const(_, true)));
            let how = if part.bare { format!("a class in `{label}`") } else { format!("a class `{label}` can hold") };
            views.push((i, if local { Where::Block } else { Where::Item }, quote!(&[#(#alts),*]), how));
        }
        if !part.bare {
            let ty = type_param(part.src);
            views.push((
                i,
                Where::Fn,
                quote_spanned!(span=> #p::alts(#ty::__TW_ALTS)),
                format!("a class `{label}` can hold"),
            ));
        }
    }
    let keys = key_slice(literal);
    let (mut in_item, mut in_block, mut in_fn) = (Vec::new(), Vec::new(), Vec::new());
    let mut place = |a: Where, b: Where, check: proc_macro2::TokenStream| match (a, b) {
        (Where::Item, Where::Item) => in_item.push(check),
        // A local const can't be named in the generic fn: such a pair isn't checked.
        (Where::Fn, Where::Block) | (Where::Block, Where::Fn) => {}
        (Where::Fn, _) | (_, Where::Fn) => in_fn.push(check),
        _ => in_block.push(check),
    };
    for (n, (i, w, alts, how)) in views.iter().enumerate() {
        if !literal.is_empty() {
            let msgs =
                literal.iter().map(|k| format!("`{}` conflicts with {how}: {}", k.class, conflict_reason(&k.props)));
            place(
                *w,
                Where::Item,
                quote_spanned!(span=> if let Some(i) = #p::first_hit(#alts, #keys) { panic!("{}", [#(#msgs),*][i]) }),
            );
        }
        for (j, w2, alts2, _) in views.iter().skip(n + 1) {
            let (a, b) = (&parts[*i], &parts[*j]);
            if a.src == b.src {
                continue;
            }
            let msg = format!(
                "`{{{}}}` and `{{{}}}` contain conflicting classes (same properties); which one wins depends on stylesheet order",
                a.label, b.label
            );
            place(*w, *w2, quote_spanned!(span=> if #p::intersect(#alts, #alts2) { panic!("{}", #msg) }));
        }
    }
    [in_item, in_block, in_fn]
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
        // The impls with no classes, so uses of the enum don't add errors of their own.
        Err(mut e) => {
            e.extend(variant_impls(&input, &[quote!(_ => ::tailwind_typed::Tw::__new("", &[]))], &[], quote!()));
            return e.into();
        }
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
    variant_impls(&input, &arms, &alts, track_manifest(&manifest)).into()
}

/// What `#[derive(TwVariant)]` expands to: `arms` map `self` to its `Tw`,
/// `alts` are every variant's keys.
fn variant_impls(
    input: &syn::DeriveInput,
    arms: &[proc_macro2::TokenStream],
    alts: &[proc_macro2::TokenStream],
    track: proc_macro2::TokenStream,
) -> proc_macro2::TokenStream {
    let name = &input.ident;
    let (impl_g, ty_g, where_g) = input.generics.split_for_impl();
    quote! {
        const _: () = { #track };
        impl #impl_g ::tailwind_typed::__private::TwConst for #name #ty_g #where_g {}
        impl #impl_g #name #ty_g #where_g {
            /// This variant's classes.
            pub const fn tw(&self) -> ::tailwind_typed::Tw {
                match self { #(#arms,)* }
            }
            #[doc(hidden)]
            pub const fn __tw_keys(&self) -> &'static [::tailwind_typed::__private::Key] {
                self.tw().__tw_keys()
            }
            #[doc(hidden)]
            pub const fn __tw_str(&self) -> &'static str {
                self.tw().as_str()
            }
        }
        impl #impl_g ::tailwind_typed::TwClasses for #name #ty_g #where_g {
            const __TW_ALTS: ::core::option::Option<&'static [&'static [::tailwind_typed::__private::Key]]> =
                ::core::option::Option::Some(&[#(#alts),*]);
            fn tw(&self) -> ::tailwind_typed::TwString {
                Self::tw(self).into()
            }
        }
    }
}

/// Checks `checked` (byte-aligned with `value`): the accepted classes' conflict
/// keys, or the errors.
fn check_literal(
    m: &Loaded,
    lit: &LitStr,
    value: &str,
    checked: &str,
) -> Result<Vec<ClassKey>, proc_macro2::TokenStream> {
    let c = m.check(checked);
    if c.diagnostics.is_empty() {
        Ok(c.keys)
    } else {
        Err(c.diagnostics.iter().map(|d| report(lit, value, d)).collect())
    }
}

/// An item that makes cargo rebuild the crate when a manifest, one of its
/// sources (the config and the inputs), the link to the projects or
/// `$TAILWIND_TYPED_MANIFEST` changes, emitted once per crate (it costs
/// compile time: rustc reads the files). include_bytes! in an unused fn: cargo tracks the file, but a
/// non-generic fn body isn't encoded in the rlib and is never linked, so the
/// bytes reach neither the rlib nor the binary. (A `const _` put them into
/// rlib metadata.)
fn track_manifest(m: &Loaded) -> proc_macro2::TokenStream {
    /// A crate and its manifests.
    type Tracked = (String, Vec<PathBuf>);
    static TRACKED: Mutex<Option<HashSet<Tracked>>> = Mutex::new(None);
    let krate = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default()
        + &std::env::var("CARGO_CRATE_NAME").unwrap_or_default();
    let manifests: Vec<PathBuf> = m.projects.iter().map(|p| p.path.clone()).collect();
    let mut tracked = TRACKED.lock().unwrap_or_else(|e| e.into_inner());
    if !tracked.get_or_insert_with(HashSet::new).insert((krate, manifests)) {
        return quote!();
    }
    // The link decides which manifests they are: a change to it is one too.
    let mut paths: Vec<PathBuf> = m.projects.first().and_then(|p| p.link.clone()).into_iter().collect();
    for p in &m.projects {
        let dir = p.path.parent().map(PathBuf::from).unwrap_or_default();
        paths.push(p.path.clone());
        // Not the legacy stylesheets: the macros don't read them (see
        // `Manifest::stale_sources`), so an edit to one rebuilds nothing.
        // A source that doesn't exist can't be included.
        paths.extend(p.manifest.source_paths().map(|rel| dir.join(rel)).filter(|p| p.is_file()));
    }
    paths.sort();
    paths.dedup();
    let paths = paths.iter().map(|p| p.to_string_lossy().into_owned());
    // The variables that name the manifest and skip its collisions decide
    // too: read in the crate (the macro's own `std::env::var` is nothing
    // cargo knows of), so cargo rebuilds it when one is set, unset or changed.
    quote! {
        #[allow(dead_code)]
        fn __tailwind_typed_manifest() {
            let _ = ::core::option_env!(#MANIFEST_ENV);
            let _ = ::core::option_env!(#SKIP_COLLISIONS_ENV);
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

/// The manifests a crate is checked against: one per project it belongs to.
struct Loaded {
    projects: Vec<LoadedProject>,
}

/// A project's manifest and where it was read from.
struct LoadedProject {
    path: PathBuf,
    /// The `tailwind-typed.json` that links the crate to the project, if one does.
    link: Option<PathBuf>,
    /// What messages call the project: its config (or manifest), seen from the crate.
    name: String,
    manifest: Arc<Manifest>,
}

impl Loaded {
    /// Each project's name for messages, and its manifest.
    fn projects(&self) -> Vec<(&str, &Manifest)> {
        self.projects.iter().map(|p| (p.name.as_str(), &*p.manifest)).collect()
    }

    /// Checks a class list against every project: it must pass in each.
    fn check(&self, classes: &str) -> Checked {
        check_classes_in(&self.projects(), classes)
    }
}

/// The manifests, each parsed once per compiler process and re-read if it changed.
/// `Err` holds the compile error to emit, which is empty when this crate was
/// already told that a manifest can't be loaded.
/// A manifest whose config or inputs changed since it was generated is an
/// error: its answers may be wrong. (Its legacy stylesheets are not looked
/// at: see `Manifest::stale_sources`.) In a compiler run it is reported once per crate (at
/// the first call), and later calls check against it, so a crate doesn't get
/// one identical error per call. Elsewhere (rust-analyzer's macro server,
/// which lives on and expands calls again as they are edited) every call
/// reports it, or the error would vanish while the manifest is still stale.
/// Errors are reported at `at`.
fn load_manifest(at: &impl ToTokens) -> Result<Loaded, proc_macro2::TokenStream> {
    /// A manifest, when it was read, and its sources' mtimes when
    /// they were last hashed (a long-lived rust-analyzer process sees edits
    /// to them without the manifest changing).
    struct Cached {
        mtime: SystemTime,
        manifest: Arc<Manifest>,
        sources: Vec<Option<SystemTime>>,
        stale: Vec<String>,
        /// The crates already told that `stale` is non-empty.
        stale_reported: HashSet<String>,
    }
    // By manifest path.
    static CACHE: Mutex<Option<HashMap<PathBuf, Cached>>> = Mutex::new(None);
    let mtime = |p: &std::path::Path| std::fs::metadata(p).and_then(|m| m.modified());
    let load_one = |found: Found| -> Result<LoadedProject, String> {
        let Found { path, link, name } = found;
        let modified = mtime(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let dir = path.parent().map(PathBuf::from).unwrap_or_default();
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        let cache = cache.get_or_insert_with(HashMap::new);
        if !cache.get(&path).is_some_and(|c| c.mtime == modified) {
            let json = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
            let mut manifest = Manifest::from_json(&json).map_err(|e| format!("{}: {e}", path.display()))?;
            if std::env::var_os(SKIP_COLLISIONS_ENV).is_some_and(|v| !v.is_empty() && v != "0") {
                manifest.collisions.clear();
            }
            let manifest = Arc::new(manifest);
            cache.insert(
                path.clone(),
                Cached {
                    mtime: modified,
                    manifest,
                    sources: Vec::new(),
                    stale: Vec::new(),
                    stale_reported: HashSet::new(),
                },
            );
        }
        let c = cache.get_mut(&path).expect("just filled");
        let sources: Vec<Option<SystemTime>> =
            c.manifest.source_paths().map(|rel| mtime(&dir.join(rel)).ok()).collect();
        if sources != c.sources {
            c.stale = c.manifest.stale_sources(&dir).into_iter().map(str::to_string).collect();
            c.sources = sources;
            c.stale_reported.clear();
        }
        let krate = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default()
            + &std::env::var("CARGO_CRATE_NAME").unwrap_or_default();
        if !c.stale.is_empty() && (c.stale_reported.insert(krate) || !one_compile_per_process()) {
            return Err(format!(
                "{} is stale: {} changed since it was generated; regenerate it with `cargo tw manifest` \
                 (other tw! errors in this build may be outdated)",
                path.display(),
                c.stale.join(", ")
            ));
        }
        Ok(LoadedProject { path, link, name, manifest: c.manifest.clone() })
    };
    let load = || -> Result<Loaded, String> {
        // Every project's error at once: only a crate's first is shown.
        let (mut projects, mut errors) = (Vec::new(), Vec::new());
        for found in find_manifests()? {
            match load_one(found) {
                Ok(project) => projects.push(project),
                Err(e) => errors.push(e),
            }
        }
        if errors.is_empty() {
            Ok(Loaded { projects })
        } else {
            Err(errors.join("\n"))
        }
    };
    load().map_err(|e| {
        // A missing or unreadable manifest fails every call the same way: in
        // a compiler run, say it at the crate's first call only.
        static TOLD: Mutex<Option<HashSet<String>>> = Mutex::new(None);
        let krate = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default()
            + &std::env::var("CARGO_CRATE_NAME").unwrap_or_default();
        let first = TOLD.lock().unwrap_or_else(|e| e.into_inner()).get_or_insert_with(HashSet::new).insert(krate);
        if first || !one_compile_per_process() {
            syn::Error::new_spanned(at, e).to_compile_error()
        } else {
            proc_macro2::TokenStream::new()
        }
    })
}

/// Whether this process compiles one crate and exits (`rustc`, `rustdoc`,
/// clippy), so "once per process" means "once per build". Anything else is
/// treated as long-lived.
fn one_compile_per_process() -> bool {
    static ONE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *ONE.get_or_init(|| {
        let exe = std::env::current_exe().ok();
        let name = exe.as_deref().and_then(|p| p.file_stem()).and_then(|n| n.to_str()).unwrap_or_default();
        matches!(name, "rustc" | "rustdoc" | "clippy-driver")
    })
}

/// A manifest to check against.
struct Found {
    path: PathBuf,
    /// The link that led to it, if one did.
    link: Option<PathBuf>,
    /// See [`LoadedProject::name`].
    name: String,
}

/// The manifests to check against: `$TAILWIND_TYPED_MANIFEST` (relative to
/// the crate being compiled), else the manifest of each of the crate's
/// projects, which the nearest `tailwind-typed.json` or `tw-manifest.json` in
/// the crate's directory or its parents decides.
fn find_manifests() -> Result<Vec<Found>, String> {
    let crate_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").map_err(|_| "CARGO_MANIFEST_DIR is not set")?);
    // Seen from the crate: absolute paths make a message hard to read.
    let rel = |p: &Path| tailwind_typed_core::project::relative(&crate_dir, p).display().to_string();
    if let Ok(p) = std::env::var(MANIFEST_ENV) {
        let path = crate_dir.join(&p);
        return if path.is_file() {
            Ok(vec![Found { path, link: None, name: p }])
        } else {
            Err(format!("{MANIFEST_ENV}={} does not exist", path.display()))
        };
    }
    let projects = tailwind_typed_core::project::projects_of(&crate_dir)?;
    if projects.is_empty() {
        return Err(format!(
            "no {MANIFEST_FILE} found in {} or its parents; run `cargo tw init` in your project root to set up \
             tailwind-typed (or `cargo tw manifest` if tailwind-typed.json exists), or set {MANIFEST_ENV}",
            crate_dir.display()
        ));
    }
    projects
        .into_iter()
        .map(|p| {
            let name = rel(p.config.as_ref().unwrap_or(&p.manifest));
            if p.manifest.is_file() {
                return Ok(Found { path: p.manifest, link: p.link, name });
            }
            let linked = p.link.map(|l| format!(" (linked by {})", rel(&l))).unwrap_or_default();
            Err(format!(
                "this crate's project, {name}{linked}, has no manifest yet; run `cargo tw manifest` in its directory"
            ))
        })
        .collect()
}
