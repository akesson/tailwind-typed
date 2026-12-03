//! `cargo tw`: project tools for tailwind-typed.
//!
//!   cargo tw manifest [--check] [--report]  generate / verify tw-manifest.json (needs Node)
//!   cargo tw fmt [--check]                  sort classes in tw!/tw_fmt!/#[tw] literals (needs Node)
//!   cargo tw inline [--check]               write @source inline(…) with every checked class
//!   cargo tw dead                           legacy CSS classes no source mentions (needs Node)
//!
//! All take `--config <tailwind-typed.json>`; by default the nearest one in the
//! current directory or its parents. Sources are the `.rs` files under the
//! config's directory, honoring `.gitignore`.

mod generator;
mod literals;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str = "usage: cargo tw <manifest [--check] [--report] | fmt [--check] | inline [--check] | dead> [--config <path>]";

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
    let mut config = None;
    if let Some(i) = args.iter().position(|a| a == "--config") {
        config = Some(PathBuf::from(args.get(i + 1).ok_or(USAGE)?));
        args.drain(i..i + 2);
    }
    let config = match config {
        Some(c) => c,
        None => find_config()?,
    };
    let config = config.canonicalize().map_err(|e| format!("{}: {e}", config.display()))?;
    let root = config.parent().expect("a file has a parent").to_path_buf();
    let (cmd, flags) = args.split_first().ok_or(USAGE)?;
    let flags: Vec<&str> = flags.iter().map(String::as_str).collect();
    let check = flags.contains(&"--check");
    match cmd.as_str() {
        "manifest" => generator::run(&config, &flags),
        "fmt" => fmt(&config, &root, check),
        "inline" => inline(&config, &root, check),
        "dead" => dead(&config, &root),
        _ => Err(USAGE.into()),
    }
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

/// Sorts each run of classes between placeholders into Tailwind's order.
/// Literals spanning several lines, or with escapes, are left alone.
fn fmt(config: &Path, root: &Path, check: bool) -> Result<bool, String> {
    struct Edit {
        file: usize,
        start: usize,
        end: usize,
        open: String,
        close: String,
        tokens: Vec<String>,
        runs: Vec<(usize, usize)>, // token index ranges of class runs
    }
    let files = literal_files(root);
    let mut edits = Vec::new();
    let mut skipped = 0;
    for (fi, (_, src, lits)) in files.iter().enumerate() {
        for l in lits {
            let token = &src[l.start..l.end];
            let (open, content, close) = literals::split_delimiters(token);
            let toks = literals::tokens(content, l.format);
            let escaped = !open.starts_with('r') && toks.iter().any(|t| !literals::is_placeholder(t) && t.contains('\\'));
            if content.contains('\n') || escaped {
                skipped += 1;
                continue;
            }
            let mut runs = Vec::new();
            let mut i = 0;
            while i < toks.len() {
                if literals::is_placeholder(toks[i]) {
                    i += 1;
                    continue;
                }
                let s = i;
                while i < toks.len() && !literals::is_placeholder(toks[i]) {
                    i += 1;
                }
                runs.push((s, i));
            }
            edits.push(Edit {
                file: fi,
                start: l.start,
                end: l.end,
                open: open.into(),
                close: close.into(),
                tokens: toks.iter().map(|t| t.to_string()).collect(),
                runs,
            });
        }
    }
    let lists: Vec<Vec<&str>> =
        edits.iter().flat_map(|e| e.runs.iter().map(|&(s, t)| e.tokens[s..t].iter().map(String::as_str).collect())).collect();
    let sorted: Vec<Vec<String>> = if lists.is_empty() {
        vec![]
    } else {
        serde_json::from_str(&generator::query(config, "--order", &serde_json::to_string(&lists).unwrap())?)
            .map_err(|e| format!("unexpected --order output: {e}"))?
    };
    let mut sorted = sorted.into_iter();
    let mut changes: BTreeMap<usize, Vec<(usize, usize, String)>> = BTreeMap::new();
    for e in &mut edits {
        for &(s, t) in &e.runs {
            let run = sorted.next().ok_or("--order returned too few lists")?;
            e.tokens.splice(s..t, run);
        }
        let new = format!("{}{}{}", e.open, e.tokens.join(" "), e.close);
        if new != files[e.file].1[e.start..e.end] {
            changes.entry(e.file).or_default().push((e.start, e.end, new));
        }
    }
    let mut unsorted = 0;
    for (fi, mut list) in changes {
        let (path, src, _) = &files[fi];
        if check {
            for (start, _, new) in &list {
                eprintln!("{}:{}: not in Tailwind order; expected {new}", rel(root, path), line_of(src, *start));
                unsorted += 1;
            }
            continue;
        }
        let mut out = src.clone();
        list.sort_by_key(|c| std::cmp::Reverse(c.0));
        for (start, end, new) in &list {
            out.replace_range(*start..*end, new);
        }
        std::fs::write(path, out).map_err(|e| format!("{}: {e}", path.display()))?;
        println!("sorted {} literal(s) in {}", list.len(), rel(root, path));
        unsorted += list.len();
    }
    if skipped > 0 {
        eprintln!("left {skipped} multi-line or escaped literal(s) as written");
    }
    if check && unsorted > 0 {
        eprintln!("{unsorted} literal(s) not sorted; run `cargo tw fmt`");
        return Ok(false);
    }
    if unsorted == 0 {
        println!("all class literals are in Tailwind order");
    }
    Ok(true)
}

// ---------------------------------------------------------------------------

/// Every class written in a tw!/tw_fmt!/#[tw] literal.
fn checked_classes(root: &Path) -> BTreeSet<String> {
    let mut classes = BTreeSet::new();
    for (_, src, lits) in literal_files(root) {
        for l in lits {
            let Some(value) = literals::value(&src[l.start..l.end]) else { continue };
            for t in literals::tokens(&value, l.format) {
                if !(l.format && literals::is_placeholder(t)) {
                    classes.insert(t.to_string());
                }
            }
        }
    }
    classes
}

/// Writes the config's `inline` file: `@source inline("…")` with every class
/// the macros checked. With `@source not` for the `.rs` files in the Tailwind
/// input, Tailwind then generates exactly those classes and nothing for words
/// in legacy class strings.
fn inline(config: &Path, root: &Path, check: bool) -> Result<bool, String> {
    let cfg: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(config).map_err(|e| e.to_string())?)
        .map_err(|e| format!("{}: {e}", config.display()))?;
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
    let current = std::fs::read_to_string(&out).unwrap_or_default();
    if check {
        if current != css {
            eprintln!("{} is stale; run `cargo tw inline`", rel(root, &out));
            return Ok(false);
        }
        println!("{} is up to date ({} classes)", rel(root, &out), classes.len());
        return Ok(true);
    }
    if current != css {
        std::fs::write(&out, css).map_err(|e| format!("{}: {e}", out.display()))?;
    }
    println!("wrote {} ({} classes)", rel(root, &out), classes.len());
    Ok(true)
}

// ---------------------------------------------------------------------------

/// Legacy CSS classes that no source file spells out, outside tw! literals.
fn dead(config: &Path, root: &Path) -> Result<bool, String> {
    let legacy: Vec<String> = serde_json::from_str(&generator::query(config, "--legacy-classes", "")?)
        .map_err(|e| format!("unexpected --legacy-classes output: {e}"))?;
    let mut words = BTreeSet::new();
    for path in sources(root, &["rs", "html", "js", "mjs", "ts", "jsx", "tsx"]) {
        let Ok(mut src) = std::fs::read_to_string(&path) else { continue };
        if path.extension().is_some_and(|e| e == "rs") {
            // Inside tw! literals a class is a Tailwind use, not a legacy one.
            if let Ok(lits) = literals::find(&src) {
                for l in lits.iter().rev() {
                    src.replace_range(l.start..l.end, &" ".repeat(l.end - l.start));
                }
            }
        }
        for w in src.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')) {
            if !w.is_empty() {
                words.insert(w.to_string());
            }
        }
    }
    let unused: Vec<&String> = legacy.iter().filter(|c| !words.contains(c.as_str())).collect();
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
