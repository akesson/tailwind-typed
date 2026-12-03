//! `tw!`, `tw_fmt!` and `#[derive(TwVariant)]`: see the `tailwind-typed` crate.

use proc_macro::TokenStream;

use proc_macro2::Span;
use quote::{format_ident, quote, quote_spanned};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
use syn::punctuated::Punctuated;
use syn::{Expr, LitStr, Token};
use tailwind_typed_core::{check, class_keys, ClassKey, Diagnostic, Manifest};

const MANIFEST_FILE: &str = "tw-manifest.json";
const MANIFEST_ENV: &str = "TAILWIND_TYPED_MANIFEST";

/// A checked class list: `tw!("flex gap-2")` → `tailwind_typed::Tw`. See the `tailwind-typed` crate.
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
    let value = lit.value();
    match load_and_check(&lit, &value, &value) {
        Ok((track, m)) => {
            let value = tw_value(&m, &value);
            quote!({ #track #value }).into()
        }
        Err(errors) => quote!({ #errors ::tailwind_typed::Tw::__new("", &[]) }).into(),
    }
}

/// `Tw::__new("classes", &[keys])` for an already checked literal.
fn tw_value(m: &Manifest, value: &str) -> proc_macro2::TokenStream {
    let classes = value.split_whitespace().collect::<Vec<_>>().join(" ");
    let keys = class_keys(m, value).into_iter().map(|k| k.key);
    quote!(::tailwind_typed::Tw::__new(#classes, &[#(#keys),*]))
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
/// `tw_fmt!("{BADGE} px-2 {size} {item.class()}")` → `String`, like `format!`.
/// The literal classes are checked; each `{...}` must stand for whole classes
/// (separated by whitespace) and be a `TwClasses` value. Conflicts between the
/// literal and the parts, and between parts, are checked where the classes are
/// known at compile time: `const` items (`{BASE}`) and `TwVariant` enums.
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
    let (lit, args) = match syn::parse::Parser::parse(parser, input) {
        Ok(x) => x,
        Err(e) => {
            return syn::Error::new(e.span(), format!("tw_fmt! takes a format string literal and arguments: {e}"))
                .to_compile_error()
                .into()
        }
    };
    let value = lit.value();
    let fail = |errors: proc_macro2::TokenStream| quote!({ #errors ::std::string::String::new() }).into();
    let parsed = match parse_format(&value) {
        Ok(p) => p,
        Err(d) => return fail(report(&lit, &value, &d)),
    };

    // Each part: the expression and how messages name it. Explicit arguments
    // become `__tw_a{i}`; inline placeholders get their own variable.
    let positional: Vec<&FmtArg> = args.iter().filter(|a| a.name.is_none()).collect();
    if let Some(a) = args.iter().skip_while(|a| a.name.is_none()).find(|a| a.name.is_none()) {
        return syn::Error::new_spanned(&a.expr, "positional arguments must come before named ones").to_compile_error().into();
    }
    let mut used = vec![false; args.len()];
    let mut parts: Vec<(String, Expr)> = Vec::new(); // (label, expr) per placeholder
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
        let (label, expr) = if let Some(i) = arg_index {
            let Some(a) = positional.get(i) else {
                return fail(report(&lit, &value, &d(format!("no argument for `{}`", &value[ph.start..ph.end]))));
            };
            used[i] = true;
            (format!("argument {i}"), a.expr.clone())
        } else if let Some(i) = args.iter().position(|a| a.name.as_ref().is_some_and(|n| n == inner)) {
            used[i] = true;
            (inner.to_string(), args[i].expr.clone())
        } else {
            match syn::parse_str::<Expr>(inner) {
                Ok(e) => (inner.to_string(), e),
                Err(e) => return fail(report(&lit, &value, &d(format!("not a Rust expression: {e}")))),
            }
        };
        parts.push((label, expr));
    }
    if let Some(i) = used.iter().position(|u| !u) {
        return syn::Error::new_spanned(&args[i].expr, "argument never used in the tw_fmt! string").to_compile_error().into();
    }

    let (track, m) = match load_and_check(&lit, &value, &parsed.checked) {
        Ok(x) => x,
        Err(errors) => return fail(errors),
    };
    let literal = class_keys(&m, &parsed.checked);
    let span = lit.span();
    let vars: Vec<_> = (0..parts.len()).map(|i| format_ident!("__tw_v{i}")).collect();
    let exprs = parts.iter().map(|(_, e)| e);
    let checks = conflict_checks(&parts, &literal, span);
    // The string is assembled directly: literal pieces (`{{` unescaped) and parts, in order.
    let pieces: Vec<String> = parsed.pieces.iter().map(|p| p.replace("{{", "{").replace("}}", "}")).collect();
    let capacity = pieces.iter().map(String::len).sum::<usize>();
    let (first, rest) = pieces.split_first().expect("one more piece than placeholders");
    quote_spanned!(span=> {
        #track
        #(let #vars = &(#exprs);)*
        #checks
        let mut __tw_s = ::std::string::String::with_capacity(#capacity);
        __tw_s.push_str(#first);
        #(
            __tw_s.push_str(::tailwind_typed::__private::TwClasses::tw_str(#vars));
            __tw_s.push_str(#rest);
        )*
        __tw_s
    })
    .into()
}

/// `{BASE}`, `{styles::BADGE}`: a path ending in an UPPER_CASE name, which by
/// Rust convention is a `const`, so its keys can be read in a const context.
fn const_path(e: &Expr) -> Option<&syn::Path> {
    let Expr::Path(p) = e else { return None };
    let last = p.path.segments.last()?;
    let name = last.ident.to_string();
    let upper = name.chars().any(|c| c.is_ascii_uppercase())
        && name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
    let has_self = p.path.segments.first().is_some_and(|s| s.ident == "Self");
    (p.qself.is_none() && upper && !has_self && last.arguments.is_empty()).then_some(&p.path)
}

/// Compile-time conflict checks between the literal classes and the parts.
/// `const` parts are checked in a plain `const` item (reported by `cargo check`).
/// Type-level parts (`TwVariant` enums) need the part's type, which only the
/// compiler knows: they're checked in a generic fn's inline `const`, which is
/// evaluated when the fn is instantiated, i.e. by `cargo build`.
fn conflict_checks(parts: &[(String, Expr)], literal: &[ClassKey], span: Span) -> proc_macro2::TokenStream {
    if parts.is_empty() {
        return quote!();
    }
    let both = |k: &ClassKey| k.props.iter().map(|p| format!("`{p}`")).collect::<Vec<_>>().join(", ");
    let order = "which one wins depends on stylesheet order";
    let consts: Vec<Option<&syn::Path>> = parts.iter().map(|(_, e)| const_path(e)).collect();
    let tys: Vec<_> = (0..parts.len()).map(|i| format_ident!("__TwT{i}")).collect();
    let p = quote!(::tailwind_typed::__private);
    // panic! in a const takes a format string: `{size}` would be read as a capture.
    let esc = |m: String| m.replace('{', "{{").replace('}', "}}");
    let mut const_checks = Vec::new();
    let mut type_checks = Vec::new();
    for (i, (label, _)) in parts.iter().enumerate() {
        let ty = &tys[i];
        for k in literal {
            let key = k.key;
            if let Some(path) = consts[i] {
                let msg = esc(format!("`{}` conflicts with a class in `{{{label}}}`: both set {}; {order}", k.class, both(k)));
                const_checks.push(quote_spanned!(span=> if #p::contains(#path.__tw_keys(), #key) { panic!(#msg) }));
            }
            let msg = esc(format!("`{}` conflicts with a class `{{{label}}}` can hold: both set {}; {order}", k.class, both(k)));
            type_checks.push(quote_spanned!(span=> if #p::alts_contain(#ty::__TW_ALTS, #key) { panic!(#msg) }));
        }
        for (j, (other, _)) in parts.iter().enumerate().skip(i + 1) {
            let msg = esc(format!("`{{{label}}}` and `{{{other}}}` contain conflicting classes (same properties); {order}"));
            let tj = &tys[j];
            if let (Some(a), Some(b)) = (consts[i], consts[j]) {
                const_checks.push(quote_spanned!(span=> if #p::intersects(#a.__tw_keys(), #b.__tw_keys()) { panic!(#msg) }));
            }
            type_checks.push(quote_spanned!(span=> if #p::alts_alts_intersect(#ty::__TW_ALTS, #tj::__TW_ALTS) { panic!(#msg) }));
            if let Some(a) = consts[i] {
                type_checks.push(quote_spanned!(span=> if #p::alts_intersect(#tj::__TW_ALTS, #a.__tw_keys()) { panic!(#msg) }));
            }
            if let Some(b) = consts[j] {
                type_checks.push(quote_spanned!(span=> if #p::alts_intersect(#ty::__TW_ALTS, #b.__tw_keys()) { panic!(#msg) }));
            }
        }
    }
    let vars: Vec<_> = (0..parts.len()).map(|i| format_ident!("__tw_v{i}")).collect();
    let const_item = (!const_checks.is_empty()).then(|| quote_spanned!(span=> const _: () = { #(#const_checks)* };));
    quote_spanned!(span=>
        #const_item
        #[allow(non_snake_case)]
        fn __tw_check<#(#tys: ?Sized + #p::TwClasses),*>(#(_: &#tys),*) {
            #(const { #type_checks })*
        }
        __tw_check(#(#vars),*);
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
    let mut errors = proc_macro2::TokenStream::new();
    let mut arms = Vec::new();
    let mut alts = Vec::new();
    let mut track = None;
    for v in &data.variants {
        if !matches!(v.fields, syn::Fields::Unit) {
            errors.extend(syn::Error::new_spanned(&v.fields, "TwVariant supports unit variants only").to_compile_error());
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
        let value = lit.value();
        match load_and_check(&lit, &value, &value) {
            Ok((t, m)) => {
                track.get_or_insert(t);
                let tw = tw_value(&m, &value);
                let keys = class_keys(&m, &value).into_iter().map(|k| k.key);
                let ident = &v.ident;
                arms.push(quote!(Self::#ident => #tw));
                alts.push(quote!(&[#(#keys),*]));
            }
            Err(e) => errors.extend(e),
        }
    }
    if !errors.is_empty() {
        return errors.into();
    }
    let name = &input.ident;
    let (impl_g, ty_g, where_g) = input.generics.split_for_impl();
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
        }
        impl #impl_g ::tailwind_typed::TwClasses for #name #ty_g #where_g {
            const __TW_ALTS: ::core::option::Option<&'static [&'static [u64]]> =
                ::core::option::Option::Some(&[#(#alts),*]);
            fn tw_str(&self) -> &str {
                self.tw().as_str()
            }
        }
    }
    .into()
}

struct Placeholder {
    /// Text between the braces.
    inner: String,
    start: usize,
    end: usize,
}

struct Format {
    /// The literal with every placeholder blanked (same byte offsets): what gets checked.
    checked: String,
    /// The literal text between placeholders (one more than placeholders), still escaped.
    pieces: Vec<String>,
    placeholders: Vec<Placeholder>,
}

/// Splits a format string into checkable text and placeholders: `{}`, `{0}`,
/// `{name}` (an argument or a captured variable) or any expression
/// (`{item.class()}`, `{Size::Md.tw()}`).
fn parse_format(value: &str) -> Result<Format, Diagnostic> {
    let bytes = value.as_bytes();
    let mut checked = bytes.to_vec();
    let mut pieces = Vec::new();
    let mut placeholders = Vec::new();
    let mut i = 0;
    let mut copied = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'{' | b'}' if bytes.get(i + 1) == Some(&bytes[i]) => i += 2,
            b'}' => {
                return Err(Diagnostic { start: i, end: i + 1, message: "unmatched `}` in format string (write `}}`)".into() })
            }
            b'{' => {
                let end = matching_brace(bytes, i).ok_or_else(|| Diagnostic {
                    start: i,
                    end: value.len(),
                    message: "unclosed `{` in format string".into(),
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
                    });
                }
                let inner = &value[i + 1..end - 1];
                if has_format_spec(inner) {
                    return Err(Diagnostic {
                        start: i,
                        end,
                        message: format!("`{}`: format specs don't apply to class lists", &value[i..end]),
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
fn matching_brace(bytes: &[u8], open: usize) -> Option<usize> {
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

/// Checks `checked` (byte-aligned with `value`). Ok: an item that makes cargo
/// rebuild when the manifest changes, and the manifest. Err: the errors.
fn load_and_check(
    lit: &LitStr,
    value: &str,
    checked: &str,
) -> Result<(proc_macro2::TokenStream, Arc<Manifest>), proc_macro2::TokenStream> {
    let (path, manifest) = load_manifest().map_err(|e| syn::Error::new(lit.span(), e).to_compile_error())?;
    let diags = check(&manifest, checked);
    if !diags.is_empty() {
        return Err(diags.iter().map(|d| report(lit, value, d)).collect());
    }
    let path = path.to_string_lossy().into_owned();
    // include_bytes! in an unused fn: cargo tracks the file (rebuilds when the
    // manifest changes), but a non-generic fn body isn't encoded in the rlib
    // and is never linked, so the bytes reach neither the rlib nor the binary.
    // (A `const _` with the bytes put the manifest into rlib metadata.)
    let track = quote! {
        #[allow(dead_code)]
        fn __tailwind_typed_manifest() {
            let _ = include_bytes!(#path);
        }
    };
    Ok((track, manifest))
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

type Loaded = (PathBuf, Arc<Manifest>);

/// The manifest, parsed once per compiler process and re-read if it changed.
fn load_manifest() -> Result<Loaded, String> {
    static CACHE: Mutex<Option<(PathBuf, SystemTime, Arc<Manifest>)>> = Mutex::new(None);
    let path = find_manifest()?;
    let mtime = std::fs::metadata(&path).and_then(|m| m.modified()).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((p, t, m)) = cache.as_ref() {
        if *p == path && *t == mtime {
            return Ok((path, m.clone()));
        }
    }
    let json = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
    let manifest = Arc::new(Manifest::from_json(&json).map_err(|e| format!("{}: {e}", path.display()))?);
    *cache = Some((path.clone(), mtime, manifest.clone()));
    Ok((path, manifest))
}

/// `$TAILWIND_TYPED_MANIFEST` (relative to the crate being compiled), else the
/// nearest `tw-manifest.json` in the crate's directory or one of its parents.
fn find_manifest() -> Result<PathBuf, String> {
    let crate_dir = PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").map_err(|_| "CARGO_MANIFEST_DIR is not set")?);
    if let Ok(p) = std::env::var(MANIFEST_ENV) {
        let p = crate_dir.join(p);
        return if p.is_file() { Ok(p) } else { Err(format!("{MANIFEST_ENV}={} does not exist", p.display())) };
    }
    let mut dir: Option<&Path> = Some(&crate_dir);
    while let Some(d) = dir {
        let candidate = d.join(MANIFEST_FILE);
        if candidate.is_file() {
            return Ok(candidate);
        }
        dir = d.parent();
    }
    Err(format!(
        "no {MANIFEST_FILE} found in {} or its parents; generate one with tailwind-typed's generator \
         (node generator/tw-manifest.mjs tailwind-typed.json) or set {MANIFEST_ENV}",
        crate_dir.display()
    ))
}

