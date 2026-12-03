//! `cargo tw`: project tools for tailwind-typed.
//!
//! ```text
//! cargo tw init [--input <css>]           write tailwind-typed.json and generate the manifest
//! cargo tw manifest [--check] [--report]  generate / verify tw-manifest.json (needs Node)
//! cargo tw fmt [--check]                  sort classes in `tw!`/`tw_fmt!`/`#[tw]` literals (needs Node)
//! cargo tw inline [--check]               write @source inline(…) with every checked class
//! cargo tw lint                           list rsx `class: "…"` strings nothing checks
//! cargo tw migrate [--check]              wrap the `class: "…"` strings that pass the check in `tw!`
//! cargo tw dead                           legacy CSS classes no source mentions (needs Node)
//! cargo tw check                          every `--check` above, plus `lint` if enabled: for CI
//! ```
//!
//! All take `--config <tailwind-typed.json>`; by default the nearest one in the
//! current directory or its parents. Sources are the `.rs` files under the
//! config's directory, honoring `.gitignore`.

mod generator;
mod literals;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "usage: cargo tw <init [--input <css>] | manifest [--check] [--report] | fmt [--check] \
                     | inline [--check] | lint | migrate [--check] | dead | check> [--config <path>]";

fn main() -> ExitCode {
    match run() {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<bool, String> {
    // `cargo tw x` runs `cargo-tw tw x`.
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().is_some_and(|a| a == "tw") {
        args.remove(0);
    }
    let config = match args.iter().position(|a| a == "--config") {
        Some(i) => {
            let c = PathBuf::from(args.get(i + 1).ok_or(USAGE)?);
            args.drain(i..i + 2);
            Some(c)
        }
        None => None,
    };
    let (cmd, flags) = args.split_first().ok_or(USAGE)?;
    let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
    if cmd == "init" {
        return init(config, &flags);
    }
    let config = match config {
        Some(c) => c,
        None => find_config()?,
    };
    let config = canonical(&config)?;
    let root = config.parent().expect("a file has a parent").to_path_buf();
    let check = flags.contains(&"--check");
    match cmd.as_str() {
        "manifest" => generator::run(&config, &flags),
        "fmt" => fmt(&config, &root, check),
        "inline" => inline(&config, &root, check),
        "lint" => lint(&root),
        "migrate" => migrate(&config, &root, check),
        "dead" => dead(&config, &root),
        "check" => check_all(&config, &root),
        _ => Err(USAGE.into()),
    }
}

/// `"<path>: <error>"`, for `map_err`.
pub(crate) fn at<E: std::fmt::Display>(p: &Path) -> impl Fn(E) -> String + '_ {
    move |e| format!("{}: {e}", p.display())
}

/// The absolute path, without Windows' `\\?\` prefix (which Node and error
/// messages don't need).
fn canonical(p: &Path) -> Result<PathBuf, String> {
    let c = p.canonicalize().map_err(at(p))?;
    let s = c.to_string_lossy();
    Ok(match s.strip_prefix(r"\\?\") {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => c,
    })
}

/// The config as JSON.
pub(crate) fn read_config(config: &Path) -> Result<serde_json::Value, String> {
    serde_json::from_str(&std::fs::read_to_string(config).map_err(at(config))?).map_err(at(config))
}

/// The manifest the config writes, if it exists; an error if it is stale (as
/// `tw!` would report).
fn load_manifest(config: &Path, root: &Path) -> Result<Option<tailwind_typed_core::Manifest>, String> {
    let cfg = read_config(config)?;
    let rel = cfg.get("manifest").and_then(|v| v.as_str()).unwrap_or(tailwind_typed_core::MANIFEST_FILE);
    // `~/…` as the generator reads it.
    let path = match (rel.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => root.join(rel),
    };
    let Ok(json) = std::fs::read_to_string(&path) else { return Ok(None) };
    let manifest = tailwind_typed_core::Manifest::from_json(&json).map_err(at(&path))?;
    let stale = manifest.stale_inputs(path.parent().unwrap_or(root));
    if !stale.is_empty() {
        return Err(format!(
            "{} is stale: {} changed since it was generated; regenerate it with `cargo tw manifest`",
            path.display(),
            stale.join(", ")
        ));
    }
    Ok(Some(manifest))
}

fn find_config() -> Result<PathBuf, String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    cwd.ancestors()
        .map(|d| d.join("tailwind-typed.json"))
        .find(|p| p.is_file())
        .ok_or_else(|| format!("no tailwind-typed.json in {} or its parents (pass --config)", cwd.display()))
}

/// Source files under `root` with one of `exts`, honoring .gitignore.
fn sources(root: &Path, exts: &[&str]) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = ignore::WalkBuilder::new(root)
        .build()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()))
        .map(|e| e.into_path())
        .filter(|p| p.extension().and_then(|e| e.to_str()).is_some_and(|e| exts.contains(&e)))
        .collect();
    files.sort();
    files
}

/// Every `.rs` file with its class literals. Files that don't lex are skipped with a warning.
fn literal_files(root: &Path) -> Vec<(PathBuf, String, Vec<literals::Literal>)> {
    let mut out = Vec::new();
    for path in sources(root, &["rs"]) {
        let Ok(src) = std::fs::read_to_string(&path) else { continue };
        if !src.contains("tw!") && !src.contains("tw_fmt!") && !src.contains("#[tw(") {
            continue;
        }
        match literals::find(&src) {
            Ok(lits) if !lits.is_empty() => out.push((path, src, lits)),
            Ok(_) => {}
            Err(e) => eprintln!("warning: skipping {}: {e}", path.display()),
        }
    }
    out
}

fn rel<'a>(root: &Path, p: &'a Path) -> std::borrow::Cow<'a, str> {
    p.strip_prefix(root).unwrap_or(p).to_string_lossy()
}

fn line_of(src: &str, byte: usize) -> usize {
    src[..byte].matches('\n').count() + 1
}

// ---------------------------------------------------------------------------

/// The literal's text as runs of classes between `tw_fmt!` placeholders, with
/// each placeholder's source text. `None` if it can't be edited as written
/// (escape sequences, or a format string the macro would reject anyway).
/// A raw string has no escapes: its `\` is a character.
fn runs(content: &str, raw: bool, format: bool) -> Option<(Vec<&str>, Vec<&str>)> {
    if !raw && content.contains('\\') {
        return None;
    }
    if !format {
        return Some((vec![content], vec![]));
    }
    let f = tailwind_typed_core::format::parse_format(content).ok()?;
    let mut runs = Vec::new();
    let mut at = 0;
    for ph in &f.placeholders {
        runs.push(&content[at..ph.start]);
        at = ph.end;
    }
    runs.push(&content[at..]);
    Some((runs, f.placeholders.iter().map(|ph| &content[ph.start..ph.end]).collect()))
}

/// `run` with its classes replaced, in order, by `sorted`; whitespace kept.
fn put_back(run: &str, sorted: &[String]) -> String {
    let mut out = String::with_capacity(run.len());
    let mut at = 0;
    for ((start, class), new) in tailwind_typed_core::tokenize(run).into_iter().zip(sorted) {
        out.push_str(&run[at..start]);
        out.push_str(new);
        at = start + class.len();
    }
    out.push_str(&run[at..]);
    out
}

/// Sorts each run of classes between placeholders into Tailwind's order,
/// keeping the literal's whitespace and line breaks.
fn fmt(config: &Path, root: &Path, check: bool) -> Result<bool, String> {
    let files = literal_files(root);
    // (file, literal, content range, runs, placeholders) for every editable literal
    let mut found = Vec::new();
    let mut skipped = 0;
    for (fi, (_, src, lits)) in files.iter().enumerate() {
        for l in lits {
            let (open, content, close) = literals::split_delimiters(&src[l.start..l.end]);
            match runs(content, open.starts_with('r'), l.format) {
                Some((runs, placeholders)) => {
                    found.push((fi, l.start + open.len()..l.end - close.len(), runs, placeholders))
                }
                None => skipped += 1,
            }
        }
    }
    let lists: Vec<Vec<&str>> = found
        .iter()
        .flat_map(|(_, _, runs, _)| {
            runs.iter().map(|r| tailwind_typed_core::tokenize(r).into_iter().map(|(_, c)| c).collect())
        })
        .collect();
    let mut sorted = if lists.is_empty() {
        Vec::new()
    } else {
        serde_json::from_str::<Vec<Vec<String>>>(&generator::query(
            config,
            "--order",
            &serde_json::to_string(&lists).unwrap(),
        )?)
        .map_err(|e| format!("unexpected --order output: {e}"))?
    }
    .into_iter();

    // Per file: (content range, new content), in source order.
    let mut changes: Vec<Vec<(std::ops::Range<usize>, String)>> = vec![Vec::new(); files.len()];
    for (fi, range, runs, placeholders) in found {
        let mut new = String::new();
        for (i, run) in runs.iter().enumerate() {
            new.push_str(&put_back(run, &sorted.next().ok_or("--order returned too few lists")?));
            new.push_str(placeholders.get(i).copied().unwrap_or(""));
        }
        if new != files[fi].1[range.clone()] {
            changes[fi].push((range, new));
        }
    }
    let mut changed = 0;
    for ((path, src, _), list) in files.iter().zip(changes) {
        if list.is_empty() {
            continue;
        }
        changed += list.len();
        if check {
            for (range, new) in &list {
                eprintln!(
                    "{}:{}: not in Tailwind order; expected \"{new}\"",
                    rel(root, path),
                    line_of(src, range.start)
                );
            }
            continue;
        }
        let mut out = src.clone();
        for (range, new) in list.iter().rev() {
            out.replace_range(range.clone(), new);
        }
        std::fs::write(path, out).map_err(at(path))?;
        println!("sorted {} literal(s) in {}", list.len(), rel(root, path));
    }
    if skipped > 0 {
        eprintln!("left {skipped} literal(s) with escape sequences as written");
    }
    if changed == 0 {
        println!("all class literals are in Tailwind order");
    } else if check {
        eprintln!("{changed} literal(s) not sorted; run `cargo tw fmt`");
        return Ok(false);
    }
    Ok(true)
}

// ---------------------------------------------------------------------------

/// Every class written in a `tw!`/`tw_fmt!`/`#[tw]` literal: what the macros check.
fn checked_classes(root: &Path) -> BTreeSet<String> {
    let mut classes = BTreeSet::new();
    for (_, src, lits) in literal_files(root) {
        for l in lits {
            let Some(value) = literals::value(&src[l.start..l.end]) else { continue };
            let checked = if l.format {
                match tailwind_typed_core::format::parse_format(&value) {
                    Ok(f) => {
                        // `{if full { "w-full" } else { "" }}`: branches the macro checks
                        for ph in &f.placeholders {
                            if let Ok(e) = syn::parse_str::<syn::Expr>(&ph.inner) {
                                for lit in tailwind_typed_core::tails::literals(&e) {
                                    classes.extend(lit.value().split_whitespace().map(str::to_string));
                                }
                            }
                        }
                        f.checked
                    }
                    Err(_) => continue, // the macro rejects it
                }
            } else {
                value
            };
            classes.extend(checked.split_whitespace().map(str::to_string));
        }
    }
    classes
}

/// Writes the config's `inline` file: `@source inline("…")` with every class
/// the macros checked. With `@source not` for the `.rs` files in the Tailwind
/// input, Tailwind then generates exactly those classes and nothing for words
/// in legacy class strings.
fn inline(config: &Path, root: &Path, check: bool) -> Result<bool, String> {
    let cfg = read_config(config)?;
    let out = cfg
        .get("inline")
        .and_then(|v| v.as_str())
        .ok_or("set \"inline\": \"path/to/tw-inline.css\" in tailwind-typed.json")?;
    let out = root.join(out);
    let classes = checked_classes(root);
    let list = classes.iter().map(|c| c.replace('\\', "\\\\").replace('"', "\\\"")).collect::<Vec<_>>().join(" ");
    let css = format!(
        "/* Generated by `cargo tw inline` from the tw!/tw_fmt!/#[tw] literals; do not edit. */\n@source inline(\"{list}\");\n"
    );
    if std::fs::read_to_string(&out).is_ok_and(|current| current == css) {
        println!("{} is up to date ({} classes)", rel(root, &out), classes.len());
        return Ok(true);
    }
    if check {
        eprintln!("{} is stale; run `cargo tw inline`", rel(root, &out));
        return Ok(false);
    }
    std::fs::write(&out, css).map_err(at(&out))?;
    println!("wrote {} ({} classes)", rel(root, &out), classes.len());
    Ok(true)
}

// ---------------------------------------------------------------------------

/// Legacy CSS classes that no source file spells out, outside tw! literals.
fn dead(config: &Path, root: &Path) -> Result<bool, String> {
    let legacy: Vec<String> = serde_json::from_str(&generator::query(config, "--legacy-classes", "")?)
        .map_err(|e| format!("unexpected --legacy-classes output: {e}"))?;
    let mut unused: std::collections::HashSet<&str> = legacy.iter().map(String::as_str).collect();
    // Legacy classes the manifest lets tw! literals use (`allow_legacy_classes`).
    let in_tw: std::collections::HashSet<String> =
        load_manifest(config, root)?.map(|m| m.legacy_classes.into_iter().collect()).unwrap_or_default();
    for path in sources(root, &["rs", "html", "js", "mjs", "ts", "jsx", "tsx"]) {
        let Ok(mut src) = std::fs::read_to_string(&path) else { continue };
        if path.extension().is_some_and(|e| e == "rs")
            && (src.contains("tw!") || src.contains("tw_fmt!") || src.contains("#[tw("))
        {
            // Inside tw! literals a class is a Tailwind use, not a legacy one,
            // unless it's a legacy class Tailwind doesn't know.
            if let Ok(lits) = literals::find(&src) {
                for l in lits.iter().rev() {
                    if !in_tw.is_empty() {
                        for class in literals::value(&src[l.start..l.end]).unwrap_or_default().split_whitespace() {
                            if in_tw.contains(class) {
                                unused.remove(class);
                            }
                        }
                    }
                    src.replace_range(l.start..l.end, &" ".repeat(l.end - l.start));
                }
            }
        }
        // Words as identifiers (`.card`, `classname(card)`), and as tokens
        // of a class attribute or string (`w-1/2`, `md:flex`).
        let ident = src.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-'));
        let token = src.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '`'));
        for w in ident.chain(token) {
            unused.remove(w);
        }
        if unused.is_empty() {
            break;
        }
    }
    let unused: Vec<&String> = legacy.iter().filter(|c| unused.contains(c.as_str())).collect();
    for c in &unused {
        println!("{c}");
    }
    eprintln!(
        "{} of {} legacy classes are not spelled out in any source file (outside tw! literals). \
         Classes assembled at runtime (format!, derive prefixes) show up here too: check before deleting.",
        unused.len(),
        legacy.len()
    );
    Ok(true)
}

// ---------------------------------------------------------------------------

/// rsx `class: "…"` strings nothing checks, and `unchecked(…)` uses. Fails
/// when there is a raw class string.
fn lint(root: &Path) -> Result<bool, String> {
    let mut raw = 0;
    let mut unchecked = 0;
    for path in sources(root, &["rs"]) {
        let Ok(src) = std::fs::read_to_string(&path) else { continue };
        if !src.contains("class") && !src.contains("unchecked") {
            continue;
        }
        let (found, calls) = match literals::raw_classes(&src) {
            Ok(x) => x,
            Err(e) => {
                eprintln!("warning: skipping {}: {e}", path.display());
                continue;
            }
        };
        for r in &found {
            println!(
                "{}:{}: unchecked class string {}",
                rel(root, &path),
                line_of(&src, r.start),
                &src[r.start..r.end]
            );
        }
        for at in &calls {
            println!("{}:{}: note: unchecked(…)", rel(root, &path), line_of(&src, *at));
        }
        raw += found.len();
        unchecked += calls.len();
    }
    if raw > 0 {
        eprintln!(
            "{raw} class string(s) nothing checks; use tw!(\"…\") or tw_fmt!(\"…\") (`cargo tw migrate` wraps those that pass)"
        );
    } else {
        println!("no unchecked class strings ({unchecked} deliberate unchecked(…) use(s))");
    }
    Ok(raw == 0)
}

/// Rewrites rsx `class: "…"` strings that pass the check to `class: tw!("…")`,
/// importing `tw` where the file doesn't. Strings with `{…}` (rsx formatting)
/// or that fail the check are listed and left alone.
fn migrate(config: &Path, root: &Path, check: bool) -> Result<bool, String> {
    let manifest = load_manifest(config, root)?.ok_or("no manifest yet; run `cargo tw manifest` first")?;
    let (mut wrapped, mut left) = (0, 0);
    for path in sources(root, &["rs"]) {
        let Ok(src) = std::fs::read_to_string(&path) else { continue };
        if !src.contains("class") {
            continue;
        }
        let Ok((found, _)) = literals::raw_classes(&src) else { continue };
        let mut edits: Vec<(std::ops::Range<usize>, String)> = Vec::new();
        for r in &found {
            let token = &src[r.start..r.end];
            let line = line_of(&src, r.start);
            let Some(value) = literals::value(token) else { continue };
            if value.contains('{') {
                println!(
                    "{}:{line}: left as is: {token} is formatted; use tw_fmt! with checked parts",
                    rel(root, &path)
                );
                left += 1;
                continue;
            }
            match tailwind_typed_core::check(&manifest, &value).first() {
                None => {
                    if check {
                        println!("{}:{line}: can be wrapped in tw!: {token}", rel(root, &path));
                    }
                    edits.push((r.start..r.end, format!("tw!({token})")))
                }
                Some(d) => {
                    println!("{}:{line}: left as is: {token}: {}", rel(root, &path), d.message);
                    left += 1;
                }
            }
        }
        if edits.is_empty() {
            continue;
        }
        wrapped += edits.len();
        if check {
            continue;
        }
        let mut out = src.clone();
        for (range, new) in edits.iter().rev() {
            out.replace_range(range.clone(), new);
        }
        // The import goes before every edit, so its offset holds in `out`.
        if let Some((at, line)) = tw_import_at(&src) {
            out.insert_str(at, line);
        }
        std::fs::write(&path, out).map_err(at(&path))?;
        println!("wrapped {} class string(s) in {}", edits.len(), rel(root, &path));
    }
    eprintln!("{wrapped} class string(s) {}, {left} left as is", if check { "can be wrapped" } else { "wrapped" });
    Ok(!(check && wrapped > 0))
}

/// The `use tailwind_typed::tw;` line to insert into `src`, and where: after
/// its shebang, inner attributes and `//!` docs, before any class string. `None`
/// if `src` already brings `tw` into scope (`use tailwind_typed::tw;`,
/// `{tw, Tw}`, a glob) or doesn't parse.
fn tw_import_at(src: &str) -> Option<(usize, &'static str)> {
    use syn::spanned::Spanned;
    fn names_tw(t: &syn::UseTree, under: bool) -> bool {
        match t {
            syn::UseTree::Path(p) => names_tw(&p.tree, under || p.ident == "tailwind_typed"),
            syn::UseTree::Name(n) => under && n.ident == "tw",
            syn::UseTree::Rename(r) => under && r.rename == "tw",
            syn::UseTree::Glob(_) => under,
            syn::UseTree::Group(g) => g.items.iter().any(|i| names_tw(i, under)),
        }
    }
    const USE: &str = "use tailwind_typed::tw;\n";
    let file = syn::parse_file(src).ok()?;
    if file.items.iter().any(|i| matches!(i, syn::Item::Use(u) if names_tw(&u.tree, false))) {
        return None;
    }
    // `parse_file` strips a BOM and a shebang line (up to its newline): its
    // offsets start after them.
    let bom = if src.starts_with('\u{feff}') { 3 } else { 0 };
    let rest = &src[bom..];
    let shebang = rest.starts_with("#!") && !rest.starts_with("#![");
    let offset = bom + if shebang { rest.find('\n').unwrap_or(rest.len()) } else { 0 };
    let Some(end) = file.attrs.iter().map(|a| a.span().byte_range().end).max() else {
        return Some(if shebang { ((offset + 1).min(src.len()), USE) } else { (bom, USE) });
    };
    let end = (end + offset).min(src.len());
    let line_end = src[end..].find('\n').map_or(src.len(), |n| end + n);
    if src[end..line_end].trim().is_empty() {
        Some(((line_end + 1).min(src.len()), USE))
    } else {
        // Code on the attribute's line: break the line right after it.
        Some((end, "\nuse tailwind_typed::tw;\n"))
    }
}

// ---------------------------------------------------------------------------

/// Writes `tailwind-typed.json` in the current directory (or `--config`) and
/// generates the manifest.
fn init(config: Option<PathBuf>, flags: &[&str]) -> Result<bool, String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let config = config.unwrap_or_else(|| cwd.join("tailwind-typed.json"));
    if config.exists() {
        return Err(format!("{} already exists", config.display()));
    }
    let dir = config.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(&cwd).to_path_buf();
    let dir = canonical(&dir)?;
    let input = match flags.iter().position(|f| *f == "--input") {
        Some(i) => PathBuf::from(flags.get(i + 1).ok_or(USAGE)?),
        None => {
            // The stylesheet that imports Tailwind.
            let found: Vec<PathBuf> = sources(&dir, &["css"])
                .into_iter()
                .filter(|p| {
                    std::fs::read_to_string(p)
                        .is_ok_and(|c| c.contains("@import \"tailwindcss\"") || c.contains("@import 'tailwindcss'"))
                })
                .collect();
            match found.as_slice() {
                [] => return Err("no stylesheet with `@import \"tailwindcss\"` found; pass --input <css>".into()),
                [one] => one.clone(),
                [first, rest @ ..] => {
                    eprintln!(
                        "using {}; also found {} (pass --input to choose)",
                        rel(&dir, first),
                        rest.iter().map(|p| rel(&dir, p).into_owned()).collect::<Vec<_>>().join(", ")
                    );
                    first.clone()
                }
            }
        }
    };
    let input = canonical(&input)?;
    let input = rel(&dir, &input).replace('\\', "/");
    let cfg = format!(
        "{{\n  \"tailwind_version\": {},\n  \"input\": {},\n  \"legacy\": [],\n  \"bans\": {{ \"variants\": {{}}, \"utilities\": {{}} }}\n}}\n",
        serde_json::Value::from(generator::pinned_version()),
        serde_json::Value::from(input)
    );
    std::fs::write(&config, cfg).map_err(at(&config))?;
    println!("wrote {}", config.display());
    let config = canonical(&config)?;
    if !generator::run(&config, &[])? {
        return Ok(false);
    }
    println!(
        "\nnext:\n  \
         - set \"tailwind_version\" to the Tailwind your build uses (now {})\n  \
         - add `tailwind-typed` to your crates (features = [\"dioxus\"] for rsx)\n  \
         - in CI: `cargo tw check`",
        generator::pinned_version()
    );
    Ok(true)
}

/// Every check, for CI: the manifest is fresh, literals are sorted, the
/// inline file is current (if configured), and with `"lint": true` no class
/// string goes unchecked.
fn check_all(config: &Path, root: &Path) -> Result<bool, String> {
    let cfg = read_config(config)?;
    let mut ok = generator::run(config, &["--check"])?;
    ok &= fmt(config, root, true)?;
    if cfg.get("inline").is_some() {
        ok &= inline(config, root, true)?;
    }
    if cfg.get("lint").and_then(|v| v.as_bool()) == Some(true) {
        ok &= lint(root)?;
    }
    Ok(ok)
}

#[cfg(test)]
mod tests {
    use super::{runs, tw_import_at};

    #[test]
    fn finds_tw_imports() {
        assert_eq!(tw_import_at("use tailwind_typed::tw;"), None);
        assert_eq!(tw_import_at("use tailwind_typed::{tw_fmt, tw, Tw};"), None);
        assert_eq!(tw_import_at("use tailwind_typed::*;"), None);
        assert_eq!(tw_import_at("use tailwind_typed::{tw_fmt, Tw};").map(|x| x.0), Some(0));
        assert_eq!(tw_import_at("use other::tw;").map(|x| x.0), Some(0));
    }

    #[test]
    fn use_goes_after_inner_attributes() {
        let src = "//! Docs.\n//! More.\n#![allow(x, y = \"]\")]\n\nuse a::b;\n";
        assert_eq!(&src[tw_import_at(src).unwrap().0..], "\nuse a::b;\n");
        let insert = |src: &str| {
            let (at, line) = tw_import_at(src).unwrap();
            format!("{}{line}{}", &src[..at], &src[at..])
        };
        assert_eq!(insert("fn f() {}"), "use tailwind_typed::tw;\nfn f() {}");
        assert_eq!(insert("\u{feff}fn f() {}"), "\u{feff}use tailwind_typed::tw;\nfn f() {}");
        assert_eq!(insert("#!/usr/bin/env x\nfn f() {}"), "#!/usr/bin/env x\nuse tailwind_typed::tw;\nfn f() {}");
        assert_eq!(
            insert("#!/usr/bin/env x\n#![allow(x)]\nfn f() {}"),
            "#!/usr/bin/env x\n#![allow(x)]\nuse tailwind_typed::tw;\nfn f() {}"
        );
        assert_eq!(insert("#![allow(x)] fn f() {}"), "#![allow(x)]\nuse tailwind_typed::tw;\n fn f() {}");
    }

    #[test]
    fn backslash_only_blocks_non_raw_literals() {
        assert_eq!(runs(r"content-['\\'] p-2", false, false), None);
        assert_eq!(runs(r"content-['\\'] p-2", true, false), Some((vec![r"content-['\\'] p-2"], vec![])));
    }
}
