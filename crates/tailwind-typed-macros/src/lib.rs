//! `tw!`, `tw_fmt!` and `#[derive(TwVariant)]`: see the `tailwind-typed` crate.

use proc_macro::TokenStream;

use proc_macro2::Span;
use quote::{format_ident, quote, quote_spanned};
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
    let manifest = match load_manifest(&lit) {
        Ok(m) => m,
        Err(e) => return e.into(),
    };
    match check_literal(&manifest, &lit, &value, &value) {
        Ok(keys) => {
            let track = track_manifest(&manifest);
            let value = tw_value(&value, &keys);
            quote!({ #track #value }).into()
        }
        Err(errors) => quote!({ #errors ::tailwind_typed::Tw::__new("", &[]) }).into(),
    }
}

/// `Tw::__new("classes", &[keys])` for a checked literal.
fn tw_value(value: &str, keys: &[ClassKey]) -> proc_macro2::TokenStream {
    let classes = value.split_whitespace().collect::<Vec<_>>().join(" ");
    let keys = keys.iter().map(|k| k.key);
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
        return syn::Error::new_spanned(&a.expr, "positional arguments must come before named ones")
            .to_compile_error()
            .into();
    }
    let mut used = vec![false; args.len()];
    // (label, expr) per placeholder.
    let mut parts: Vec<(String, Expr)> = Vec::new();
    // Each part's variable: one per explicit argument, which (like `format!`)
    // is evaluated once however many placeholders use it.
    let mut vars: Vec<syn::Ident> = Vec::new();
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
        let (label, expr, arg) = if let Some(i) = arg_index {
            let Some(a) = positional.get(i) else {
                return fail(report(&lit, &value, &d(format!("no argument for `{}`", &value[ph.start..ph.end]))));
            };
            (format!("argument {i}"), a.expr.clone(), Some(i))
        } else if let Some(i) = args.iter().position(|a| a.name.as_ref().is_some_and(|n| n == inner)) {
            (inner.to_string(), args[i].expr.clone(), Some(i))
        } else {
            match syn::parse_str::<Expr>(inner) {
                Ok(e) => (inner.to_string(), e, None),
                Err(e) => return fail(report(&lit, &value, &d(format!("not a Rust expression: {e}")))),
            }
        };
        let var = match arg {
            Some(i) => format_ident!("__tw_a{i}"),
            None => format_ident!("__tw_v{}", parts.len()),
        };
        let first_use = match arg {
            Some(i) => !std::mem::replace(&mut used[i], true),
            None => true,
        };
        if first_use {
            lets.push((var.clone(), expr.clone()));
        }
        vars.push(var);
        parts.push((label, expr));
    }
    if let Some(i) = used.iter().position(|u| !u) {
        return syn::Error::new_spanned(&args[i].expr, "argument never used in the tw_fmt! string")
            .to_compile_error()
            .into();
    }

    let manifest = match load_manifest(&lit) {
        Ok(m) => m,
        Err(e) => return fail(e),
    };
    let literal = match check_literal(&manifest, &lit, &value, &parsed.checked) {
        Ok(keys) => keys,
        Err(errors) => return fail(errors),
    };
    let track = track_manifest(&manifest);
    let span = lit.span();
    let (let_vars, let_exprs): (Vec<_>, Vec<_>) = lets.into_iter().unzip();
    let checks = conflict_checks(&parts, &vars, &literal, span);
    // The string is assembled directly: literal pieces (`{{` unescaped) and parts, in order.
    let pieces: Vec<String> = parsed.pieces.iter().map(|p| p.replace("{{", "{").replace("}}", "}")).collect();
    let capacity = pieces.iter().map(String::len).sum::<usize>();
    let (first, rest) = pieces.split_first().expect("one more piece than placeholders");
    let strs: Vec<_> = (0..parts.len()).map(|i| format_ident!("__tw_s{i}")).collect();
    quote_spanned!(span=> {
        #track
        #(let #let_vars = &(#let_exprs);)*
        #checks
        #(let #strs: &str = ::tailwind_typed::__private::TwClasses::tw_str(#vars);)*
        let mut __tw_s = ::std::string::String::with_capacity(#capacity #(+ #strs.len())*);
        __tw_s.push_str(#first);
        #(
            __tw_s.push_str(#strs);
            __tw_s.push_str(#rest);
        )*
        __tw_s
    })
    .into()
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

/// Compile-time conflict checks: the literal classes against each part, and
/// the parts against each other. Each part's classes are a list of
/// alternatives (`&[&[u64]]`: one per value it can hold); one const block per
/// part reports the first conflicting literal class.
fn conflict_checks(
    parts: &[(String, Expr)],
    vars: &[syn::Ident],
    literal: &[ClassKey],
    span: Span,
) -> proc_macro2::TokenStream {
    if parts.is_empty() {
        return quote!();
    }
    let p = quote!(::tailwind_typed::__private);
    let tys: Vec<_> = (0..parts.len()).map(|i| format_ident!("__TwT{i}")).collect();
    let kinds: Vec<Known> = parts.iter().map(|(_, e)| known(e)).collect();
    let alts: Vec<_> = kinds
        .iter()
        .zip(&tys)
        .map(|(k, ty)| match k {
            Known::Const(path) | Known::LocalConst(path) => quote_spanned!(span=> &[#path.__tw_keys()]),
            Known::ByType => quote_spanned!(span=> #p::alts(#ty::__TW_ALTS)),
        })
        .collect();
    let keys: Vec<u64> = literal.iter().map(|k| k.key).collect();
    let (mut in_item, mut in_block, mut in_fn) = (Vec::new(), Vec::new(), Vec::new());
    let mut place = |a: &Known, b: Option<&Known>, check: proc_macro2::TokenStream| match (a, b) {
        (Known::Const(_), None | Some(Known::Const(_))) => in_item.push(check),
        (Known::ByType, _) | (_, Some(Known::ByType)) => {
            // A local const can't be named in the generic fn: such a pair isn't checked.
            if !matches!((a, b), (Known::LocalConst(_), _) | (_, Some(Known::LocalConst(_)))) {
                in_fn.push(check)
            }
        }
        _ => in_block.push(check),
    };
    for (i, (label, _)) in parts.iter().enumerate() {
        if !keys.is_empty() {
            let how =
                if matches!(kinds[i], Known::ByType) { "a class `{label}` can hold" } else { "a class in `{label}`" };
            let msgs = literal.iter().map(|k| {
                format!(
                    "`{}` conflicts with {}: {}",
                    k.class,
                    how.replace("{label}", &format!("{{{label}}}")),
                    conflict_reason(&k.props)
                )
            });
            let a = &alts[i];
            place(
                &kinds[i],
                None,
                quote_spanned!(span=> if let Some(i) = #p::first_hit(#a, &[#(#keys),*]) { panic!("{}", [#(#msgs),*][i]) }),
            );
        }
        for (j, (other, _)) in parts.iter().enumerate().skip(i + 1) {
            let msg = format!("`{{{label}}}` and `{{{other}}}` contain conflicting classes (same properties); which one wins depends on stylesheet order");
            let (a, b) = (&alts[i], &alts[j]);
            place(&kinds[i], Some(&kinds[j]), quote_spanned!(span=> if #p::intersect(#a, #b) { panic!("{}", #msg) }));
        }
    }
    let item = (!in_item.is_empty()).then(|| quote_spanned!(span=> const _: () = { #(#in_item)* };));
    let block = (!in_block.is_empty()).then(|| quote_spanned!(span=> const { #(#in_block)* };));
    // Also enforces `TwClasses` on every part.
    quote_spanned!(span=>
        #item
        #block
        #[allow(non_snake_case)]
        fn __tw_check<#(#tys: ?Sized + #p::TwClasses),*>(#(_: &#tys),*) {
            #(const { #in_fn };)*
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
        let value = lit.value();
        match check_literal(&manifest, &lit, &value, &value) {
            Ok(keys) => {
                let ident = &v.ident;
                let tw = tw_value(&value, &keys);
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

/// An item that makes cargo rebuild the crate when the manifest changes,
/// emitted once per crate (it costs compile time: rustc reads the file).
/// include_bytes! in an unused fn: cargo tracks the file, but a non-generic fn
/// body isn't encoded in the rlib and is never linked, so the bytes reach
/// neither the rlib nor the binary. (A `const _` put them into rlib metadata.)
fn track_manifest(m: &Loaded) -> proc_macro2::TokenStream {
    static TRACKED: Mutex<Option<HashSet<(String, PathBuf)>>> = Mutex::new(None);
    let krate = std::env::var("CARGO_MANIFEST_DIR").unwrap_or_default()
        + &std::env::var("CARGO_CRATE_NAME").unwrap_or_default();
    let mut tracked = TRACKED.lock().unwrap_or_else(|e| e.into_inner());
    if !tracked.get_or_insert_with(HashSet::new).insert((krate, m.path.clone())) {
        return quote!();
    }
    let path = m.path.to_string_lossy().into_owned();
    quote! {
        #[allow(dead_code)]
        fn __tailwind_typed_manifest() {
            let _ = include_bytes!(#path);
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
/// Errors are reported at `at`.
fn load_manifest(at: &impl quote::ToTokens) -> Result<Loaded, proc_macro2::TokenStream> {
    static CACHE: Mutex<Option<(PathBuf, SystemTime, Arc<Manifest>)>> = Mutex::new(None);
    let load = || -> Result<Loaded, String> {
        let path = find_manifest()?;
        let mtime =
            std::fs::metadata(&path).and_then(|m| m.modified()).map_err(|e| format!("{}: {e}", path.display()))?;
        let mut cache = CACHE.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((p, t, m)) = cache.as_ref() {
            if *p == path && *t == mtime {
                return Ok(Loaded { path, manifest: m.clone() });
            }
        }
        let json = std::fs::read_to_string(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        let manifest = Arc::new(Manifest::from_json(&json).map_err(|e| format!("{}: {e}", path.display()))?);
        *cache = Some((path.clone(), mtime, manifest.clone()));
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
