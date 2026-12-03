//! `tw!` — see the `tailwind-typed` crate.

use proc_macro::TokenStream;

use quote::quote;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::SystemTime;
use syn::LitStr;
use tailwind_typed_core::{check, Diagnostic, Manifest};

const MANIFEST_FILE: &str = "tw-manifest.json";
const MANIFEST_ENV: &str = "TAILWIND_TYPED_MANIFEST";

/// A checked class list: `tw!("flex gap-2")` → `&'static str`. See the `tailwind-typed` crate.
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
    expand(&lit, &value, &value, |track| {
        let classes = value.split_whitespace().collect::<Vec<_>>().join(" ");
        quote!({ #track #classes })
    })
}

/// A checked class list with interpolated parts, for rsx `class:` attributes:
/// `tw_fmt!("{BADGE} px-2 {surface} {item.class()}")` → `String`, like `format!`.
/// The literal classes are checked; each `{...}` must stand for whole classes
/// (separated by whitespace), so a class can't be assembled at runtime (`p-{n}`).
/// As in rsx, a placeholder may hold any expression, not only a name.
#[proc_macro]
pub fn tw_fmt(input: TokenStream) -> TokenStream {
    let parser = |stream: syn::parse::ParseStream| -> syn::Result<(LitStr, proc_macro2::TokenStream)> {
        Ok((stream.parse()?, stream.parse()?))
    };
    let (lit, args) = match syn::parse::Parser::parse(parser, input) {
        Ok(x) => x,
        Err(e) => {
            return syn::Error::new(e.span(), "tw_fmt! takes a format string literal: tw_fmt!(\"{BASE} px-2 {extra}\")")
                .to_compile_error()
                .into()
        }
    };
    let value = lit.value();
    let parsed = match parse_format(&value) {
        Ok(p) => p,
        Err(d) => return report(&lit, &value, &d).into(),
    };
    let mut exprs = Vec::new();
    for (i, (src, start, end)) in parsed.exprs.iter().enumerate() {
        match syn::parse_str::<syn::Expr>(src) {
            Ok(e) => {
                let name = quote::format_ident!("__tw_arg{i}");
                exprs.push(quote!(#name = #e));
            }
            Err(e) => {
                let d = Diagnostic { start: *start, end: *end, message: format!("not a Rust expression: {e}") };
                return report(&lit, &value, &d).into();
            }
        }
    }
    expand(&lit, &value, &parsed.checked, |track| {
        if exprs.is_empty() {
            // Re-emitting the user's literal token keeps `{name}` captures resolving at the call site.
            quote!({ #track ::std::format!(#lit #args #(, #exprs)*) })
        } else {
            // Same span as the user's literal, so implicit `{name}` captures still resolve there.
            let format = LitStr::new(&parsed.format, lit.span());
            quote!({ #track ::std::format!(#format #args #(, #exprs)*) })
        }
    })
}

struct Format {
    /// The literal with every placeholder blanked (same byte offsets): what gets checked.
    checked: String,
    /// The format string for `format!`, with expression placeholders renamed `{__tw_argN}`.
    format: String,
    /// Expression placeholders: (source, start, end) in the literal.
    exprs: Vec<(String, usize, usize)>,
}

/// Splits a format string into checkable text and placeholders. `{}`, `{0}`,
/// `{name}` and `{name:spec}` stay as they are for `format!`. Anything else
/// (`{item.class()}`, `{Size::Md.class()}`) is an expression, passed as a named
/// argument so positional numbering isn't disturbed.
fn parse_format(value: &str) -> Result<Format, Diagnostic> {
    let bytes = value.as_bytes();
    let mut checked = bytes.to_vec();
    let mut format = String::with_capacity(value.len());
    let mut exprs = Vec::new();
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
                if !is_format_arg(inner) {
                    format.push_str(&value[copied..i]);
                    format.push_str(&format!("{{__tw_arg{}}}", exprs.len()));
                    copied = end;
                    exprs.push((inner.trim().to_string(), i, end));
                }
                checked[i..end].fill(b' ');
                i = end;
            }
            _ => i += 1,
        }
    }
    format.push_str(&value[copied..]);
    let checked = String::from_utf8(checked).expect("only ASCII bytes were replaced");
    Ok(Format { checked, format, exprs })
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

/// What `format!` itself accepts in braces: empty, an index or an identifier,
/// optionally followed by `:spec`.
fn is_format_arg(inner: &str) -> bool {
    let arg = match inner.find(':') {
        Some(p) if inner[p + 1..].starts_with(':') => return false, // a path: `Size::Md`
        Some(p) => &inner[..p],
        None => inner,
    };
    let arg = arg.trim();
    let arg = arg.strip_prefix("r#").unwrap_or(arg);
    arg.is_empty()
        || arg.bytes().all(|b| b.is_ascii_digit())
        || (arg.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && arg.chars().all(|c| c.is_ascii_alphanumeric() || c == '_'))
}

/// Checks `checked` (byte-aligned with `value`) and, if clean, builds the
/// expansion. `track` is an item that makes cargo rebuild on manifest changes.
fn expand(
    lit: &LitStr,
    value: &str,
    checked: &str,
    output: impl FnOnce(proc_macro2::TokenStream) -> proc_macro2::TokenStream,
) -> TokenStream {
    let (path, manifest) = match load_manifest() {
        Ok(m) => m,
        Err(e) => return syn::Error::new(lit.span(), e).to_compile_error().into(),
    };
    let diags = check(&manifest, checked);
    if !diags.is_empty() {
        let errors = diags.iter().map(|d| report(lit, value, d));
        // A block, so several errors are statements and the expression still has type &str.
        return quote!({ #(#errors)* "" }).into();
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
    output(track).into()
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

