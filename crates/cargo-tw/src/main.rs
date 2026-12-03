//! `cargo tw`: project tools for tailwind-typed.
//!
//! ```text
//! cargo tw init [--input <css>]           write tailwind-typed.json and generate the manifest
//! cargo tw manifest [--check] [--report]  generate / verify tw-manifest.json (needs Node)
//! cargo tw fmt [--check]                  sort classes in `tw!`/`tw_fmt!`/`#[tw]` literals (needs Node)
//! cargo tw inline [--check]               write @source inline(…) with every checked class
//! cargo tw lint                           list rsx `class:` strings nothing checks
//! cargo tw migrate [--check]              wrap the rsx `class:` strings that pass the check in `tw!`
//! cargo tw dead                           legacy CSS classes no source mentions (needs Node)
//! cargo tw check                          every `--check` above, plus `lint` if enabled: for CI
//! cargo tw install                        install the generator for the configured Tailwind (needs Node)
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

const USAGE: &str = "\
usage: cargo tw <command> [--config <tailwind-typed.json>]

commands:
  init [--input <css>]           write tailwind-typed.json and generate the manifest
  manifest [--check] [--report]  generate / verify tw-manifest.json (needs Node)
  fmt [--check]                  sort classes in `tw!`/`tw_fmt!`/`#[tw]` literals (needs Node)
  inline [--check]               write @source inline(…) with every checked class
  lint                           list rsx `class:` strings nothing checks
  migrate [--check]              wrap the rsx `class:` strings that pass the check in `tw!`
  dead                           legacy CSS classes no source mentions (needs Node)
  check                          every `--check` above, plus `lint` if enabled: for CI
  install                        install the generator for the configured Tailwind
                                 into the user cache (needs Node), e.g. in a CI image

options:
  --config <path>  the config to use; by default the nearest tailwind-typed.json
                   in the current directory or its parents
  -h, --help       print this help
  -V, --version    print the version";

/// What the command line asks for.
#[derive(Debug, PartialEq)]
enum Cli {
    Help,
    Version,
    Run(Args),
}

/// A command with its flags.
#[derive(Debug, PartialEq, Default)]
struct Args {
    cmd: String,
    config: Option<PathBuf>,
    input: Option<PathBuf>,
    check: bool,
    report: bool,
}

/// The flags `cmd` takes besides `--config`; `None` for an unknown command.
fn command_flags(cmd: &str) -> Option<&'static [&'static str]> {
    Some(match cmd {
        "init" => &["--input"],
        "manifest" => &["--check", "--report"],
        "fmt" | "inline" | "migrate" => &["--check"],
        "lint" | "dead" | "check" | "install" => &[],
        _ => return None,
    })
}

/// Parses the arguments after the binary name (and after `tw`, which
/// `cargo tw` passes). Strict: an unknown command or flag, a flag the command
/// doesn't take, a missing value or a stray argument is an error naming it.
fn parse_args(args: &[String]) -> Result<Cli, String> {
    let args = match args.split_first() {
        Some((first, rest)) if first == "tw" => rest,
        _ => args,
    };
    // Help and version, wherever they are, even with other mistakes.
    if args.first().is_some_and(|a| a == "help") || args.iter().any(|a| a == "-h" || a == "--help") {
        return Ok(Cli::Help);
    }
    if args.iter().any(|a| a == "-V" || a == "--version") {
        return Ok(Cli::Version);
    }
    let (mut cmd, mut config, mut input, mut check, mut report) = (None, None, None, false, false);
    let mut it = args.iter();
    while let Some(a) = it.next() {
        let mut value = |name: &str, slot: &mut Option<PathBuf>| -> Result<(), String> {
            if slot.is_some() {
                return Err(format!("{name} given twice"));
            }
            match it.next() {
                Some(v) if !v.starts_with('-') => {
                    *slot = Some(PathBuf::from(v));
                    Ok(())
                }
                _ => Err(format!("{name} needs a value")),
            }
        };
        match a.as_str() {
            "--config" => value("--config", &mut config)?,
            "--input" | "--check" | "--report" if cmd.is_none() => {
                return Err(format!("`{a}` before the command; it goes after it"))
            }
            flag @ ("--input" | "--check" | "--report") => {
                let c: &str = cmd.as_deref().expect("the arm above takes `None`");
                if !command_flags(c).expect("checked when set").contains(&flag) {
                    return Err(format!("`cargo tw {c}` doesn't take `{flag}`"));
                }
                match flag {
                    "--input" => value("--input", &mut input)?,
                    "--check" => check = true,
                    _ => report = true,
                }
            }
            a if a.starts_with('-') => return Err(format!("unknown flag `{a}`")),
            a if cmd.is_none() => {
                if command_flags(a).is_none() {
                    return Err(format!("unknown command `{a}`"));
                }
                cmd = Some(a.to_string());
            }
            a => return Err(format!("unexpected argument `{a}`")),
        }
    }
    let cmd = cmd.ok_or("no command given")?;
    Ok(Cli::Run(Args { cmd, config, input, check, report }))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args = match parse_args(&args) {
        Ok(Cli::Help) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Ok(Cli::Version) => {
            println!("cargo-tw {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Ok(Cli::Run(args)) => args,
        Err(e) => {
            eprintln!("error: {e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match run(args) {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Args) -> Result<bool, String> {
    if args.cmd == "init" {
        return init(args.config, args.input);
    }
    let config = match args.config {
        Some(c) => c,
        None => find_config()?,
    };
    let config = canonical(&config)?;
    let root = config.parent().expect("a file has a parent").to_path_buf();
    let check = args.check;
    match args.cmd.as_str() {
        "manifest" => {
            let flags = [(args.check, "--check"), (args.report, "--report")];
            generator::run(&config, &flags.iter().filter(|f| f.0).map(|f| f.1).collect::<Vec<_>>())
        }
        "fmt" => fmt(&config, &root, check),
        "inline" => inline(&config, &root, check),
        "lint" => lint(&root),
        "migrate" => migrate(&config, &root, check),
        "dead" => dead(&config, &root),
        "check" => check_all(&config, &root),
        "install" => generator::install_for(&config).map(|dir| {
            println!("the generator is installed in {}", dir.display());
            true
        }),
        _ => unreachable!("parse_args accepts only known commands"),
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
        .map(|d| d.join(CONFIG_FILE))
        .find(|p| p.is_file())
        .ok_or_else(|| format!("no tailwind-typed.json in {} or its parents (pass --config)", cwd.display()))
}

/// The config's default file name.
const CONFIG_FILE: &str = "tailwind-typed.json";

/// Source files of the project at `root` with one of `exts`, honoring
/// .gitignore. A subdirectory with a `tailwind-typed.json` of its own is
/// another project (an app with its own Tailwind input and manifest, whose
/// crates the macro checks against that manifest): its files are left to it.
fn sources(root: &Path, exts: &[&str]) -> Vec<PathBuf> {
    files_under(root, exts, false)
}

/// [`sources`], or with `nested`, also the files of the projects inside.
fn files_under(root: &Path, exts: &[&str], nested: bool) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = ignore::WalkBuilder::new(root)
        .filter_entry(move |e| nested || e.depth() == 0 || !e.path().join(CONFIG_FILE).is_file())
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
    // Tailwind expands braces in `@source inline("…")` (`p-{2,4}`), so a class
    // with a brace would be generated as some other class, or not parse.
    let braces: Vec<&str> = classes.iter().filter(|c| c.contains(['{', '}'])).map(String::as_str).collect();
    if !braces.is_empty() {
        return Err(format!(
            "`@source inline(…)` can't hold a class with braces (Tailwind expands them): {}. \
             Write it without braces (a CSS variable, like `content-(--my-content)`), or don't use \"inline\"",
            braces.join(" ")
        ));
    }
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
    // Anywhere under the root, nested projects included: a use is a use.
    for path in files_under(root, &["rs", "html", "js", "mjs", "ts", "jsx", "tsx"], true) {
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

/// rsx `class:` strings nothing checks (also in the branches of a conditional
/// value), and `unchecked(…)` uses. Fails when there is a raw class string.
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
        // An empty branch (`else { "" }`) has nothing to check.
        let found: Vec<_> = found
            .iter()
            .flat_map(|a| &a.literals)
            .filter(|r| literals::value(&src[r.start..r.end]).is_none_or(|v| !v.trim().is_empty()))
            .collect();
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

/// Whether one `class:` attribute's string literals (`attr`, ranges into
/// `src`) can be wrapped in `tw!`: all of them or none, since wrapping only
/// some branches of `if a { "x" } else { "y" }` gives them different types.
/// `Err` has the reason each one is left as is. `error` is the check's first
/// message for a class list.
fn wrappable(src: &str, attr: &literals::Attribute, error: impl Fn(&str) -> Option<String>) -> Result<(), Vec<String>> {
    if let Some(why) = attr.unwrappable {
        return Err(attr.literals.iter().map(|r| format!("{}: {why}", &src[r.clone()])).collect());
    }
    let attr = &attr.literals;
    let reasons: Vec<Option<String>> = attr
        .iter()
        .map(|r| {
            let token = &src[r.clone()];
            match literals::value(token) {
                None => Some(format!("{token} is not a plain string")),
                Some(v) if v.contains('{') => Some(format!("{token} is formatted; use tw_fmt! with checked parts")),
                Some(v) => error(&v).map(|e| format!("{token}: {e}")),
            }
        })
        .collect();
    if reasons.iter().all(Option::is_none) {
        return Ok(());
    }
    Err(attr
        .iter()
        .zip(reasons)
        .map(|(r, why)| {
            why.unwrap_or_else(|| {
                format!("{}: another string of this class attribute can't be wrapped", &src[r.clone()])
            })
        })
        .collect())
}

/// Rewrites rsx `class: "…"` strings that pass the check to `class: tw!("…")`
/// (in every branch of a conditional value), importing `tw` where the file
/// doesn't. Strings with `{…}` (rsx formatting) or that fail the check are
/// listed and left alone, with the other strings of their attribute.
fn migrate(config: &Path, root: &Path, check: bool) -> Result<bool, String> {
    let manifest = load_manifest(config, root)?.ok_or("no manifest yet; run `cargo tw manifest` first")?;
    let error = |v: &str| tailwind_typed_core::check(&manifest, v).first().map(|d| d.message.clone());
    let (mut wrapped, mut left) = (0, 0);
    for path in sources(root, &["rs"]) {
        let Ok(src) = std::fs::read_to_string(&path) else { continue };
        if !src.contains("class") {
            continue;
        }
        let Ok((found, _)) = literals::raw_classes(&src) else { continue };
        let mut edits: Vec<(std::ops::Range<usize>, String)> = Vec::new();
        for attr in &found {
            match wrappable(&src, attr, error) {
                Ok(()) => {
                    for r in &attr.literals {
                        let token = &src[r.clone()];
                        if check {
                            println!("{}:{}: can be wrapped in tw!: {token}", rel(root, &path), line_of(&src, r.start));
                        }
                        edits.push((r.clone(), format!("tw!({token})")));
                    }
                }
                Err(reasons) => {
                    for (r, why) in attr.literals.iter().zip(reasons) {
                        println!("{}:{}: left as is: {why}", rel(root, &path), line_of(&src, r.start));
                        left += 1;
                    }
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
        // Back to front, so earlier offsets hold. An attribute's strings can
        // surround another attribute (an element inside a branch): sort first.
        edits.sort_by_key(|(range, _)| range.start);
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
fn init(config: Option<PathBuf>, input: Option<PathBuf>) -> Result<bool, String> {
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    let config = config.unwrap_or_else(|| cwd.join(CONFIG_FILE));
    if config.exists() {
        return Err(format!("{} already exists", config.display()));
    }
    let dir = config.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(&cwd).to_path_buf();
    let dir = canonical(&dir)?;
    let input = match input {
        Some(input) => input,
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

/// The versions of `package` in a `Cargo.lock`'s text.
fn locked_versions<'a>(lock: &'a str, package: &str) -> Vec<&'a str> {
    let quoted = |line: &'a str, key: &str| line.strip_prefix(key)?.trim().strip_prefix('"')?.strip_suffix('"');
    let mut lines = lock.lines();
    let mut out = Vec::new();
    while let Some(line) = lines.next() {
        if quoted(line, "name =") == Some(package) {
            out.extend(lines.next().and_then(|next| quoted(next, "version =")));
        }
    }
    out
}

/// How a `tailwind-typed` version in the lockfile relates to this cargo-tw's.
#[derive(Debug, PartialEq)]
enum Versions {
    Same,
    /// Another patch of the same release line.
    Patch,
    Incompatible,
}

/// A version's release line: `major`, or `0.minor` before 1.0. Versions of
/// one line are compatible (they read the same manifest).
fn release_line(version: &str) -> (&str, &str) {
    let mut parts = version.split('.');
    let major = parts.next().unwrap_or_default();
    let minor = parts.next().unwrap_or_default();
    (major, if major == "0" { minor } else { "" })
}

fn compare_versions(ours: &str, theirs: &str) -> Versions {
    if ours == theirs {
        Versions::Same
    } else if release_line(ours) == release_line(theirs) {
        Versions::Patch
    } else {
        Versions::Incompatible
    }
}

/// Whether the `tailwind-typed` the project builds with (in the nearest
/// `Cargo.lock`) goes with this cargo-tw: the macro reads the manifest this
/// tool writes, so they are released together. No lockfile or no such
/// dependency: nothing to compare.
fn versions_match(root: &Path) -> bool {
    let ours = env!("CARGO_PKG_VERSION");
    let Some(lock) = root.ancestors().map(|d| d.join("Cargo.lock")).find(|p| p.is_file()) else { return true };
    let Ok(text) = std::fs::read_to_string(&lock) else { return true };
    let mut ok = true;
    for theirs in locked_versions(&text, "tailwind-typed") {
        match compare_versions(ours, theirs) {
            Versions::Same => {}
            Versions::Patch => eprintln!(
                "warning: {} has tailwind-typed {theirs}, this is cargo-tw {ours}; install the same version",
                lock.display()
            ),
            Versions::Incompatible => {
                eprintln!(
                    "error: {} has tailwind-typed {theirs}, but this is cargo-tw {ours}. They are released together: \
                     install cargo-tw {theirs} (`cargo install cargo-tw@{theirs}`), or update the dependency",
                    lock.display()
                );
                ok = false;
            }
        }
    }
    ok
}

/// Every check, for CI: the lockfile's `tailwind-typed` goes with this tool,
/// the manifest is fresh, literals are sorted, the inline file is current (if
/// configured), and with `"lint": true` no class string goes unchecked.
fn check_all(config: &Path, root: &Path) -> Result<bool, String> {
    let cfg = read_config(config)?;
    let mut ok = versions_match(root);
    ok &= generator::run(config, &["--check"])?;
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
    use super::{compare_versions, locked_versions, parse_args, runs, tw_import_at, wrappable, Args, Cli, Versions};

    #[test]
    fn a_nested_config_is_another_project() {
        let root = std::env::temp_dir().join(format!("cargo-tw-nested-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for dir in ["src", "app/src"] {
            std::fs::create_dir_all(root.join(dir)).unwrap();
            std::fs::write(root.join(dir).join("lib.rs"), "").unwrap();
        }
        std::fs::write(root.join(super::CONFIG_FILE), "{}").unwrap();
        std::fs::write(root.join("app").join(super::CONFIG_FILE), "{}").unwrap();
        let names = |files: Vec<std::path::PathBuf>| -> Vec<String> {
            files.iter().map(|p| super::rel(&root, p).replace('\\', "/")).collect()
        };
        assert_eq!(names(super::sources(&root, &["rs"])), ["src/lib.rs"]);
        assert_eq!(names(super::files_under(&root, &["rs"], true)), ["app/src/lib.rs", "src/lib.rs"]);
        // the nested project, run from its own directory, has its files
        assert_eq!(names(super::sources(&root.join("app"), &["rs"])), ["app/src/lib.rs"]);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn reads_versions_from_a_lockfile() {
        let lock = "version = 4\n\n[[package]]\nname = \"syn\"\nversion = \"3.0.10\"\n\n[[package]]\n\
                    name = \"tailwind-typed\"\nversion = \"0.1.2\"\nsource = \"git+https://x\"\n\n[[package]]\n\
                    name = \"tailwind-typed-core\"\nversion = \"0.1.0\"\n";
        assert_eq!(locked_versions(lock, "tailwind-typed"), ["0.1.2"]);
        assert!(locked_versions(lock, "missing").is_empty());
    }

    #[test]
    fn compares_release_lines() {
        assert_eq!(compare_versions("0.1.0", "0.1.0"), Versions::Same);
        assert_eq!(compare_versions("0.1.0", "0.1.3"), Versions::Patch);
        assert_eq!(compare_versions("0.1.0", "0.2.0"), Versions::Incompatible);
        assert_eq!(compare_versions("1.2.0", "1.4.1"), Versions::Patch);
        assert_eq!(compare_versions("1.2.0", "2.0.0"), Versions::Incompatible);
    }
    use std::path::PathBuf;

    fn parse(line: &str) -> Result<Cli, String> {
        parse_args(&line.split_whitespace().map(str::to_string).collect::<Vec<_>>())
    }

    #[test]
    fn parses_commands_and_their_flags() {
        let run = |cmd: &str| Args { cmd: cmd.into(), ..Args::default() };
        assert_eq!(parse("tw fmt"), Ok(Cli::Run(run("fmt"))));
        assert_eq!(parse("fmt --check"), Ok(Cli::Run(Args { check: true, ..run("fmt") })));
        assert_eq!(
            parse("tw --config a/tw.json manifest --report --check"),
            Ok(Cli::Run(Args {
                config: Some(PathBuf::from("a/tw.json")),
                check: true,
                report: true,
                ..run("manifest")
            }))
        );
        assert_eq!(
            parse("init --input app.css --config x.json"),
            Ok(Cli::Run(Args {
                input: Some(PathBuf::from("app.css")),
                config: Some(PathBuf::from("x.json")),
                ..run("init")
            }))
        );
        assert_eq!(parse("lint"), Ok(Cli::Run(run("lint"))));
    }

    #[test]
    fn rejects_what_a_command_does_not_take() {
        let err = |line: &str| parse(line).unwrap_err();
        assert_eq!(err("tw fmt --chekc"), "unknown flag `--chekc`");
        assert_eq!(err("lint --check"), "`cargo tw lint` doesn't take `--check`");
        assert_eq!(err("fmt --report"), "`cargo tw fmt` doesn't take `--report`");
        assert_eq!(err("manifest --input x.css"), "`cargo tw manifest` doesn't take `--input`");
        assert_eq!(err("fmt src/main.rs"), "unexpected argument `src/main.rs`");
        assert_eq!(err("frmt"), "unknown command `frmt`");
        assert_eq!(err("fmt --config"), "--config needs a value");
        assert_eq!(err("fmt --config --check"), "--config needs a value");
        assert_eq!(err("init --input"), "--input needs a value");
        assert_eq!(err("fmt --config a --config b"), "--config given twice");
        assert_eq!(err("--check fmt"), "`--check` before the command; it goes after it");
        assert_eq!(err("tw"), "no command given");
        assert_eq!(err(""), "no command given");
        assert_eq!(err("--config a.json"), "no command given");
    }

    #[test]
    fn help_and_version_need_no_command() {
        for line in ["--help", "-h", "help", "tw help", "fmt --help", "fmt --chekc -h", "tw --config x -h"] {
            assert_eq!(parse(line), Ok(Cli::Help), "{line}");
        }
        for line in ["--version", "-V", "tw -V"] {
            assert_eq!(parse(line), Ok(Cli::Version), "{line}");
        }
    }

    #[test]
    fn wraps_an_attribute_all_or_nothing() {
        let src = r#"if a { "flex" } else { "legacy-card" } "" "p-2 {x}""#;
        let at = |s: &str| {
            let i = src.find(s).unwrap();
            i..i + s.len()
        };
        let error = |v: &str| v.contains("legacy").then(|| "unknown class".to_string());
        let attr = |ranges: &[std::ops::Range<usize>], unwrappable| crate::literals::Attribute {
            literals: ranges.to_vec(),
            unwrappable,
        };
        assert_eq!(wrappable(src, &attr(&[at(r#""flex""#), at(r#""""#)], None), error), Ok(()));
        assert_eq!(
            wrappable(src, &attr(&[at(r#""flex""#)], Some("mixed branches")), error),
            Err(vec![r#""flex": mixed branches"#.to_string()])
        );
        assert_eq!(
            wrappable(src, &attr(&[at(r#""flex""#), at(r#""legacy-card""#)], None), error),
            Err(vec![
                r#""flex": another string of this class attribute can't be wrapped"#.to_string(),
                r#""legacy-card": unknown class"#.to_string(),
            ])
        );
        assert_eq!(
            wrappable(src, &attr(&[at(r#""p-2 {x}""#)], None), error),
            Err(vec![r#""p-2 {x}" is formatted; use tw_fmt! with checked parts"#.to_string()])
        );
    }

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
