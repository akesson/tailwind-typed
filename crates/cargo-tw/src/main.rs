//! `cargo tw`: project tools for tailwind-typed.
//!
//!   cargo tw manifest [--check] [--report]  generate / verify tw-manifest.json (needs Node)
//!   cargo tw fmt [--check]                  sort classes in `tw!`/`tw_fmt!`/`#[tw]` literals (needs Node)
//!   cargo tw inline [--check]               write @source inline(…) with every checked class
//!   cargo tw dead                           legacy CSS classes no source mentions (needs Node)
//!
//! All take `--config <tailwind-typed.json>`; by default the nearest one in the
//! current directory or its parents. Sources are the `.rs` files under the
//! config's directory, honoring `.gitignore`.

mod generator;
mod literals;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

const USAGE: &str =
    "usage: cargo tw <manifest [--check] [--report] | fmt [--check] | inline [--check] | dead> [--config <path>]";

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
            c
        }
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
        std::fs::write(path, out).map_err(|e| format!("{}: {e}", path.display()))?;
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
                    Ok(f) => f.checked,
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
    if std::fs::read_to_string(&out).is_ok_and(|current| current == css) {
        println!("{} is up to date ({} classes)", rel(root, &out), classes.len());
        return Ok(true);
    }
    if check {
        eprintln!("{} is stale; run `cargo tw inline`", rel(root, &out));
        return Ok(false);
    }
    std::fs::write(&out, css).map_err(|e| format!("{}: {e}", out.display()))?;
    println!("wrote {} ({} classes)", rel(root, &out), classes.len());
    Ok(true)
}

// ---------------------------------------------------------------------------

/// Legacy CSS classes that no source file spells out, outside tw! literals.
fn dead(config: &Path, root: &Path) -> Result<bool, String> {
    let legacy: Vec<String> = serde_json::from_str(&generator::query(config, "--legacy-classes", "")?)
        .map_err(|e| format!("unexpected --legacy-classes output: {e}"))?;
    let mut unused: std::collections::HashSet<&str> = legacy.iter().map(String::as_str).collect();
    for path in sources(root, &["rs", "html", "js", "mjs", "ts", "jsx", "tsx"]) {
        let Ok(mut src) = std::fs::read_to_string(&path) else { continue };
        if path.extension().is_some_and(|e| e == "rs")
            && (src.contains("tw!") || src.contains("tw_fmt!") || src.contains("#[tw("))
        {
            // Inside tw! literals a class is a Tailwind use, not a legacy one.
            if let Ok(lits) = literals::find(&src) {
                for l in lits.iter().rev() {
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

#[cfg(test)]
mod tests {
    use super::runs;

    #[test]
    fn backslash_only_blocks_non_raw_literals() {
        assert_eq!(runs(r"content-['\\'] p-2", false, false), None);
        assert_eq!(runs(r"content-['\\'] p-2", true, false), Some((vec![r"content-['\\'] p-2"], vec![])));
    }
}
