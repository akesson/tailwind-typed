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
//! current directory or its parents. A link (a `tailwind-typed.json` with
//! `"project"`) stands for its projects, and `--all` for every project in the
//! Cargo workspace: the command runs for each. Sources are the `.rs` files
//! under the config's directory and under the directories linked to it,
//! honoring `.gitignore`. What there is to report in a crate of several
//! projects is reported under the first of them that the command runs for.

mod generator;
mod literals;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use tailwind_typed_core::project::{self, CONFIG_FILE};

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
  --all            run the command for every project in the Cargo workspace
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
    all: bool,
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
    let (mut cmd, mut config, mut input, mut check, mut report, mut all) = (None, None, None, false, false, false);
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
            "--all" => all = true,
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
    if all && cmd == "init" {
        return Err("`cargo tw init` doesn't take `--all`".into());
    }
    Ok(Cli::Run(Args { cmd, config, input, check, report, all }))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    // Not a command of the command line: what the generator runs (generator.rs).
    if args == ["tw", "literals"] {
        return match literal_ranges() {
            Ok(()) => ExitCode::SUCCESS,
            Err(e) => {
                eprintln!("error: {e}");
                ExitCode::FAILURE
            }
        };
    }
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
    let mut ok = true;
    let configs = if args.all {
        let (projects, readable) = workspace_projects(args.config.as_deref())?;
        ok = readable;
        projects
    } else {
        let config = match &args.config {
            Some(c) => c.clone(),
            None => find_config()?,
        };
        // A link (in a crate that belongs to apps elsewhere) stands for its projects.
        project::resolve_config(&config)?.iter().map(|(c, _)| canonical(c)).collect::<Result<Vec<_>, _>>()?
    };
    // Each project under its name; one that fails doesn't stop the others.
    let named = args.all || configs.len() > 1;
    let cwd = cwd();
    for (i, config) in configs.iter().enumerate() {
        if named {
            println!("{}{}:", if i > 0 { "\n" } else { "" }, rel(&cwd, config));
        }
        ok &= run_in(&args, config, &configs).unwrap_or_else(|e| {
            eprintln!("error: {e}");
            false
        });
    }
    Ok(ok)
}

/// The directory the command is run in. One that is gone can't be canonical:
/// then it is empty, and paths in messages stay absolute.
fn cwd() -> PathBuf {
    std::env::current_dir().ok().and_then(|d| canonical(&d).ok()).unwrap_or_default()
}

/// Runs the command for the project `config` (canonical), one of `run`: the
/// projects the command runs for.
fn run_in(args: &Args, config: &Path, run: &[PathBuf]) -> Result<bool, String> {
    let check = args.check;
    let several = args.all || run.len() > 1;
    match args.cmd.as_str() {
        "manifest" => {
            let flags = [(args.check, "--check"), (args.report, "--report")];
            return generator::run(config, &flags.iter().filter(|f| f.0).map(|f| f.1).collect::<Vec<_>>());
        }
        "install" => {
            println!("the generator is installed in {}", generator::install_for(config)?.display());
            return Ok(true);
        }
        _ => {}
    }
    // With `--all`, a broken link is already reported.
    let project = Project::new(config.to_path_buf(), !args.all, run)?;
    if matches!(args.cmd.as_str(), "fmt" | "lint" | "migrate" | "check") {
        for (dir, first) in project.reported_elsewhere() {
            println!("{} is covered under {}", project.rel(dir), project.rel(first));
        }
    }
    match args.cmd.as_str() {
        "fmt" => fmt(&project, check),
        // Not every project of a workspace writes an inline file.
        "inline" if several && !has_inline(&read_config(config)?) => {
            println!("no \"inline\" in this config: nothing to write");
            Ok(true)
        }
        "inline" => inline(&project, check),
        "lint" => lint(&project),
        "migrate" => migrate(&project, check),
        "dead" => dead(&project),
        "check" => check_all(&project),
        _ => unreachable!("parse_args accepts only known commands"),
    }
}

/// The configs (canonical) of every project in the Cargo workspace of
/// `config`, or of the current directory, and whether every
/// `tailwind-typed.json` there could be read: one that can't is reported, and
/// the projects still run.
fn workspace_projects(config: Option<&Path>) -> Result<(Vec<PathBuf>, bool), String> {
    let start = match config {
        Some(c) => {
            let c = canonical(c)?;
            c.parent().ok_or_else(|| format!("{}: not a tailwind-typed.json", c.display()))?.to_path_buf()
        }
        None => canonical(&std::env::current_dir().map_err(|e| e.to_string())?)?,
    };
    let origin = workspace_root(&start).unwrap_or(start);
    let (mut projects, mut ok) = (Vec::new(), true);
    for config in files_named(&origin, CONFIG_FILE) {
        match project::resolve_config(&config) {
            // A link is not a project.
            Ok(targets) if targets.iter().any(|(target, _)| *target == config) => projects.push(config),
            Ok(_) => {}
            Err(e) => {
                eprintln!("error: {e}");
                ok = false;
            }
        }
    }
    if projects.is_empty() {
        return Err(format!("no tailwind-typed.json under {}", origin.display()));
    }
    projects.sort();
    Ok((projects, ok))
}

/// A project and the code that belongs to it.
struct Project {
    /// Its `tailwind-typed.json`.
    config: PathBuf,
    /// The config's directory.
    root: PathBuf,
    /// Directories outside `root` (or in a project nested in it) whose
    /// `tailwind-typed.json` links to this project: the macro checks their
    /// crates against this project's manifest. With each, the configs of all
    /// the projects its link names (this one among them).
    linked: Vec<(PathBuf, Vec<PathBuf>)>,
    /// The configs of the projects the command runs for (this one among them).
    run: Vec<PathBuf>,
    /// The directory the command is run in: messages name files as seen from it.
    cwd: PathBuf,
}

impl Project {
    /// `config` is canonical, and one of `run`: the configs of the projects
    /// the command runs for. With `warn`, a link that can't be read is reported.
    fn new(config: PathBuf, warn: bool, run: &[PathBuf]) -> Result<Project, String> {
        let root = config.parent().expect("a file has a parent").to_path_buf();
        let mut linked = Vec::new();
        // Links can be anywhere in the Cargo workspace.
        let origin = workspace_root(&root).filter(|w| root.starts_with(w)).unwrap_or_else(|| root.clone());
        for link in files_named(&origin, CONFIG_FILE) {
            match project::resolve_config(&link) {
                Ok(targets) => {
                    let targets: Vec<PathBuf> = targets.iter().filter_map(|(t, _)| canonical(t).ok()).collect();
                    // Not the project's own config, nor a link to other projects.
                    if link != config && targets.contains(&config) {
                        linked.push((link.parent().expect("a file has a parent").to_path_buf(), targets));
                    }
                }
                Err(e) if warn => eprintln!("warning: {e}"),
                Err(_) => {}
            }
        }
        linked.sort();
        Ok(Project { config, root, linked, run: run.to_vec(), cwd: cwd() })
    }

    /// The project's source files with one of `exts`, honoring .gitignore: the
    /// files under its directory and under the directories linked to it. A
    /// subdirectory with a `tailwind-typed.json` of its own is another project
    /// (an app with its own Tailwind input and manifest) or belongs to one (a
    /// link): its files are left to that project.
    fn sources(&self, exts: &[&str]) -> Vec<PathBuf> {
        self.files(exts, false)
    }

    /// [`Project::sources`], or with `nested`, also the files of the projects inside.
    fn files(&self, exts: &[&str], nested: bool) -> Vec<PathBuf> {
        let dirs = std::iter::once(&self.root).chain(self.linked.iter().map(|(dir, _)| dir));
        let mut files: Vec<PathBuf> = dirs.flat_map(|dir| files_under(dir, exts, nested)).collect();
        files.sort();
        files.dedup();
        files
    }

    /// `p` as seen from the directory the command is run in, for messages.
    fn rel(&self, p: &Path) -> String {
        rel(&self.cwd, p)
    }

    /// The configs of the projects that `file` (one of the project's sources)
    /// is checked against: this project's, or for a file in a directory whose
    /// link names several projects, each of theirs. As for the macro, the
    /// nearest directory above the file decides: the project's or a link's.
    fn projects_of(&self, file: &Path) -> &[PathBuf] {
        let own = (&self.root, std::slice::from_ref(&self.config));
        let dirs = self.linked.iter().map(|(dir, configs)| (dir, &configs[..])).chain([own]);
        dirs.filter(|(dir, _)| file.starts_with(dir))
            .max_by_key(|(dir, _)| dir.components().count())
            .map_or(own.1, |(_, configs)| configs)
    }

    /// Whether this project is the one that reports what concerns all of
    /// `projects` (configs, this one among them): the first of them that the
    /// command runs for. So a finding in a crate of several projects is
    /// reported once, however many of them the command runs for.
    fn first_of(&self, projects: &[PathBuf]) -> bool {
        projects.iter().find(|c| self.run.contains(c)) == Some(&self.config)
    }

    /// Whether this project reports the findings in `file`, one of its sources.
    fn reports(&self, file: &Path) -> bool {
        self.first_of(self.projects_of(file))
    }

    /// The linked directories whose findings another project of this run
    /// reports, each with that project's config.
    fn reported_elsewhere(&self) -> impl Iterator<Item = (&PathBuf, &PathBuf)> {
        self.linked.iter().filter_map(|(dir, configs)| {
            let first = configs.iter().find(|c| self.run.contains(c))?;
            (*first != self.config).then_some((dir, first))
        })
    }
}

/// The root of the Cargo workspace that `dir` is in, if it is in one.
fn workspace_root(dir: &Path) -> Option<PathBuf> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let out = std::process::Command::new(cargo)
        .args(["locate-project", "--workspace", "--message-format", "plain"])
        .current_dir(dir)
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    canonical(Path::new(String::from_utf8(out.stdout).ok()?.trim()).parent()?).ok()
}

/// The files called `name` under `root` (canonical), honoring .gitignore.
fn files_named(root: &Path, name: &str) -> Vec<PathBuf> {
    ignore::WalkBuilder::new(root)
        .build()
        .filter_map(Result::ok)
        .filter(|e| e.file_type().is_some_and(|t| t.is_file()) && e.file_name() == name)
        .map(|e| e.into_path())
        .collect()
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

/// Whether the config names an inline file: `null`, `false` and `""` are
/// unset, as for the generator.
fn has_inline(cfg: &serde_json::Value) -> bool {
    cfg.get("inline").is_some_and(|v| !(v.is_null() || v == false || v == ""))
}

/// The manifest the config writes, if it exists; an error if it is stale (as
/// `tw!` would report).
fn load_manifest(config: &Path) -> Result<Option<tailwind_typed_core::Manifest>, String> {
    let path = project::manifest_path(config, &read_config(config)?);
    let Ok(json) = std::fs::read_to_string(&path) else { return Ok(None) };
    let manifest = tailwind_typed_core::Manifest::from_json(&json).map_err(at(&path))?;
    let stale = manifest.stale_inputs(path.parent().expect("a file has a parent"));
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

/// The files under `root` with one of `exts`, honoring .gitignore; without
/// `nested`, not those in a subdirectory with a `tailwind-typed.json` of its own.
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
fn literal_files(project: &Project) -> Vec<(PathBuf, String, Vec<literals::Literal>)> {
    let mut out = Vec::new();
    for path in project.sources(&["rs"]) {
        let Ok(src) = std::fs::read_to_string(&path) else { continue };
        if !literals::may_have_literals(&src) {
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

/// `cargo-tw tw literals`, which the generator runs for the Rust files
/// Tailwind scans: reads a JSON array of files on stdin and prints, as JSON,
/// each one's class literals as byte ranges (`{file: [[start, end], …]}`).
/// The generator leaves them out of what it takes the sources to spell: they
/// are the uses the manifest is checked against.
fn literal_ranges() -> Result<(), String> {
    use std::io::IsTerminal;
    if std::io::stdin().is_terminal() {
        return Err("`tw literals` is what the generator runs: it reads a JSON array of files on stdin".into());
    }
    let input = std::io::read_to_string(std::io::stdin()).map_err(|e| e.to_string())?;
    let files: Vec<String> = serde_json::from_str(&input).map_err(|e| format!("unexpected input: {e}"))?;
    println!("{}", serde_json::to_string(&ranges_of(&files)).expect("paths and numbers"));
    Ok(())
}

/// The byte ranges of the class literals of each of `files` that has some.
/// A file that can't be read (as UTF-8) or doesn't lex is left out with a
/// warning: its literals then count as plain strings.
fn ranges_of(files: &[String]) -> BTreeMap<&str, Vec<(usize, usize)>> {
    let mut out = BTreeMap::new();
    let plain = "so its tw! literals are read as plain strings";
    for file in files {
        let src = match std::fs::read(file).map(String::from_utf8) {
            Ok(Ok(src)) => src,
            Ok(Err(_)) => {
                eprintln!("warning: {file} is not UTF-8, {plain}");
                continue;
            }
            // Gone since the generator listed it.
            Err(_) => continue,
        };
        if !literals::may_have_literals(&src) {
            continue;
        }
        match literals::find(&src) {
            Ok(lits) if !lits.is_empty() => {
                out.insert(file.as_str(), lits.iter().map(|l| (l.start, l.end)).collect());
            }
            Ok(_) => {}
            Err(e) => eprintln!("warning: {file} {e}, {plain}"),
        }
    }
    out
}

/// `p` as seen from the directory `from`, with `..` when it is outside.
fn rel(from: &Path, p: &Path) -> String {
    project::relative(from, p).to_string_lossy().into_owned()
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
/// keeping the literal's whitespace and line breaks. Projects can order
/// classes differently (a theme's breakpoints), so a file is sorted in the
/// order of its first project, whichever of its projects the command runs for.
fn fmt(project: &Project, check: bool) -> Result<bool, String> {
    let mut by_config: BTreeMap<&PathBuf, Vec<_>> = BTreeMap::new();
    for file in literal_files(project).into_iter().filter(|file| project.reports(&file.0)) {
        by_config.entry(&project.projects_of(&file.0)[0]).or_default().push(file);
    }
    let (mut changed, mut skipped) = (0, 0);
    for (config, files) in &by_config {
        // (file, literal, content range, runs, placeholders) for every editable literal
        let mut found = Vec::new();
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
        if lists.is_empty() {
            continue;
        }
        let order = generator::query(config, "--order", &serde_json::to_string(&lists).unwrap())?;
        let mut sorted = serde_json::from_str::<Vec<Vec<String>>>(&order)
            .map_err(|e| format!("unexpected --order output: {e}"))?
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
        for ((path, src, _), list) in files.iter().zip(changes) {
            if list.is_empty() {
                continue;
            }
            changed += list.len();
            if check {
                for (range, new) in &list {
                    eprintln!(
                        "{}:{}: not in Tailwind order; expected \"{new}\"",
                        project.rel(path),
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
            println!("sorted {} literal(s) in {}", list.len(), project.rel(path));
        }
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
fn checked_classes(project: &Project) -> BTreeSet<String> {
    let mut classes = BTreeSet::new();
    for (_, src, lits) in literal_files(project) {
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
fn inline(project: &Project, check: bool) -> Result<bool, String> {
    let cfg = read_config(&project.config)?;
    let out = cfg
        .get("inline")
        .and_then(|v| v.as_str())
        .ok_or("set \"inline\": \"path/to/tw-inline.css\" in tailwind-typed.json")?;
    let out = project::config_path(&project.config, out);
    let classes = checked_classes(project);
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
        println!("{} is up to date ({} classes)", project.rel(&out), classes.len());
        return Ok(true);
    }
    if check {
        eprintln!("{} is stale; run `cargo tw inline`", project.rel(&out));
        return Ok(false);
    }
    std::fs::write(&out, css).map_err(at(&out))?;
    println!("wrote {} ({} classes)", project.rel(&out), classes.len());
    Ok(true)
}

// ---------------------------------------------------------------------------

/// Legacy CSS classes that no source file spells out, outside tw! literals.
fn dead(project: &Project) -> Result<bool, String> {
    let config = &project.config;
    let legacy: Vec<String> = serde_json::from_str(&generator::query(config, "--legacy-classes", "")?)
        .map_err(|e| format!("unexpected --legacy-classes output: {e}"))?;
    let mut unused: std::collections::HashSet<&str> = legacy.iter().map(String::as_str).collect();
    // Legacy classes the manifest lets tw! literals use (`allow_legacy_classes`).
    let in_tw: std::collections::HashSet<String> =
        load_manifest(config)?.map(|m| m.legacy_classes.into_iter().collect()).unwrap_or_default();
    // Anywhere under the root, nested projects included: a use is a use.
    for path in project.files(&["rs", "html", "js", "mjs", "ts", "jsx", "tsx"], true) {
        let Ok(mut src) = std::fs::read_to_string(&path) else { continue };
        if path.extension().is_some_and(|e| e == "rs") && literals::may_have_literals(&src) {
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
fn lint(project: &Project) -> Result<bool, String> {
    let mut raw = 0;
    let mut unchecked = 0;
    for path in project.sources(&["rs"]).into_iter().filter(|path| project.reports(path)) {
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
                project.rel(&path),
                line_of(&src, r.start),
                &src[r.start..r.end]
            );
        }
        for at in &calls {
            println!("{}:{}: note: unchecked(…)", project.rel(&path), line_of(&src, *at));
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
fn migrate(project: &Project, check: bool) -> Result<bool, String> {
    // The projects a source file can be checked against: this one, and those
    // that share a linked crate with it. A string must pass in each of its file's.
    let mut configs = vec![project.config.clone()];
    for config in project.linked.iter().flat_map(|(_, configs)| configs) {
        if !configs.contains(config) {
            configs.push(config.clone());
        }
    }
    // (name in messages, manifest) for each of `configs`
    let mut manifests = Vec::new();
    for config in &configs {
        let name = project.rel(config);
        let manifest = load_manifest(config)?
            .ok_or_else(|| format!("{name} has no manifest yet; run `cargo tw manifest` first"))?;
        manifests.push((name, manifest));
    }
    type Manifests = [(String, tailwind_typed_core::Manifest)];
    let error = |manifests: &Manifests, projects: &[usize], v: &str| {
        let of: Vec<_> = projects.iter().map(|&i| (manifests[i].0.as_str(), &manifests[i].1)).collect();
        tailwind_typed_core::check_classes_in(&of, v).diagnostics.first().map(|d| d.message.clone())
    };
    // (file, source, its class attributes, whether each can be wrapped, its projects in `configs`)
    let mut files = Vec::new();
    for path in project.sources(&["rs"]) {
        let Ok(src) = std::fs::read_to_string(&path) else { continue };
        if !src.contains("class") {
            continue;
        }
        let Ok((found, _)) = literals::raw_classes(&src) else { continue };
        let projects: Vec<usize> =
            project.projects_of(&path).iter().filter_map(|c| configs.iter().position(|known| known == c)).collect();
        let verdicts: Vec<_> =
            found.iter().map(|attr| wrappable(&src, attr, |v| error(&manifests, &projects, v))).collect();
        files.push((path, src, found, verdicts, projects));
    }

    // A plain string is a spelling Tailwind emits the class for; a wrapped one
    // is a checked use. So wrapping the last plain spelling of a class with an
    // emission hazard turns the hazard into an error in the next manifest: ask
    // each project's generator what the collisions are once these strings are
    // wrapped, and leave the strings that then fail.
    // file -> the byte ranges of the strings to wrap
    let mut wrapping = BTreeMap::new();
    // For each of `configs`: whether a string to wrap spells a class with an emission hazard there.
    let mut spelled = vec![false; configs.len()];
    for (path, src, found, verdicts, projects) in &files {
        let ok = found.iter().zip(verdicts).filter(|(_, v)| v.is_ok());
        let ranges: Vec<_> = ok.flat_map(|(attr, _)| &attr.literals).collect();
        if ranges.is_empty() {
            continue;
        }
        let classes: Vec<String> = ranges.iter().filter_map(|r| literals::value(&src[r.start..r.end])).collect();
        for &i in projects {
            let emission = &manifests[i].1.emission;
            spelled[i] |= classes.iter().flat_map(|v| v.split_whitespace()).any(|class| emission.contains_key(class));
        }
        let ranges: Vec<_> = ranges.iter().map(|r| (r.start, r.end)).collect();
        wrapping.insert(path.to_string_lossy().into_owned(), ranges);
    }
    if spelled.contains(&true) {
        let json = serde_json::to_string(&wrapping).expect("paths and numbers");
        for (i, config) in configs.iter().enumerate().filter(|(i, _)| spelled[*i]) {
            manifests[i].1.collisions = serde_json::from_str(&generator::query(config, "--wrap", &json)?)
                .map_err(|e| format!("unexpected --wrap output: {e}"))?;
        }
        for (_, src, found, verdicts, projects) in &mut files {
            let wrapped_error = |v: &str| {
                error(&manifests, projects, v).map(|e| {
                    format!(
                        "once the plain strings are wrapped, {e}. Fix the legacy rule, or list the class in \
                         \"allow_collisions\" and migrate again"
                    )
                })
            };
            for (attr, verdict) in found.iter().zip(verdicts) {
                if verdict.is_ok() {
                    *verdict = wrappable(src, attr, wrapped_error);
                }
            }
        }
    }

    let (mut wrapped, mut left) = (0, 0);
    let mut edited = Vec::new();
    // The strings of a file that another project of this run reports count
    // above (they will be wrapped), and are wrapped and listed there.
    for (path, src, found, verdicts, _) in files.into_iter().filter(|file| project.reports(&file.0)) {
        let mut edits: Vec<(std::ops::Range<usize>, String)> = Vec::new();
        for (attr, verdict) in found.iter().zip(verdicts) {
            match verdict {
                Ok(()) => {
                    for r in &attr.literals {
                        let token = &src[r.clone()];
                        if check {
                            println!(
                                "{}:{}: can be wrapped in tw!: {token}",
                                project.rel(&path),
                                line_of(&src, r.start)
                            );
                        }
                        edits.push((r.clone(), format!("tw!({token})")));
                    }
                }
                Err(reasons) => {
                    for (r, why) in attr.literals.iter().zip(reasons) {
                        println!("{}:{}: left as is: {why}", project.rel(&path), line_of(&src, r.start));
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
            edited.push(path);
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
        println!("wrapped {} class string(s) in {}", edits.len(), project.rel(&path));
        edited.push(path);
    }
    eprintln!("{wrapped} class string(s) {}, {left} left as is", if check { "can be wrapped" } else { "wrapped" });
    // `tw!` needs the dependency: say which crates that use it (or will, once
    // their strings are wrapped) can't name it yet.
    let mut using: Vec<PathBuf> = literal_files(project).into_iter().map(|(path, ..)| path).collect();
    using.retain(|path| project.reports(path));
    using.extend(edited);
    let missing = cargo_metadata(&project.root).map(|m| without_dependency(&m, &using)).unwrap_or_default();
    if !missing.is_empty() {
        eprintln!(
            "\n{} crate(s) {} `tw!` without depending on `tailwind-typed`; add it \
             (with features = [\"dioxus\"] for rsx) to:",
            missing.len(),
            if check { "use, or will use," } else { "use" }
        );
        for (name, manifest) in &missing {
            eprintln!("  {} ({name})", project.rel(manifest));
        }
    }
    Ok(!(check && wrapped > 0))
}

/// `cargo metadata` for the workspace that `dir` is in, without its dependencies' packages.
fn cargo_metadata(dir: &Path) -> Option<serde_json::Value> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let out = std::process::Command::new(cargo)
        .args(["metadata", "--no-deps", "--format-version", "1"])
        .current_dir(dir)
        .stderr(std::process::Stdio::null())
        .output()
        .ok()
        .filter(|o| o.status.success())?;
    serde_json::from_slice(&out.stdout).ok()
}

/// The workspace packages (name, `Cargo.toml`) that own one of `files` and
/// have no `tailwind-typed` dependency of any kind. `metadata` is
/// `cargo metadata`'s output; a file belongs to the package whose directory
/// is nearest above it.
fn without_dependency(metadata: &serde_json::Value, files: &[PathBuf]) -> Vec<(String, PathBuf)> {
    const CRATE: &str = "tailwind-typed";
    // (directory, name, Cargo.toml, depends on tailwind-typed)
    let packages: Vec<(PathBuf, &str, PathBuf, bool)> = metadata["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let manifest = PathBuf::from(p["manifest_path"].as_str()?);
            let dir = canonical(manifest.parent()?).ok()?;
            let name = p["name"].as_str()?;
            let depends = name == CRATE || p["dependencies"].as_array()?.iter().any(|d| d["name"] == CRATE);
            Some((dir, name, manifest, depends))
        })
        .collect();
    let mut missing = BTreeSet::new();
    for file in files {
        let owner = packages.iter().filter(|p| file.starts_with(&p.0)).max_by_key(|p| p.0.components().count());
        if let Some((_, name, manifest, false)) = owner {
            missing.insert((name.to_string(), manifest.clone()));
        }
    }
    missing.into_iter().collect()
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
            let found: Vec<PathBuf> = files_under(&dir, &["css"], false)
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
                        rest.iter().map(|p| rel(&dir, p)).collect::<Vec<_>>().join(", ")
                    );
                    first.clone()
                }
            }
        }
    };
    let input = canonical(&input)?;
    let input = rel(&dir, &input).replace('\\', "/");
    // The Tailwind the project has installed, if npm installed one.
    let installed = installed_tailwind(&dir);
    let version = installed.as_deref().unwrap_or(generator::pinned_version());
    let cfg = format!(
        "{{\n  \"tailwind_version\": {},\n  \"input\": {},\n  \"legacy\": [],\n  \"bans\": {{ \"variants\": {{}}, \"utilities\": {{}} }}\n}}\n",
        serde_json::Value::from(version),
        serde_json::Value::from(input)
    );
    std::fs::write(&config, cfg).map_err(at(&config))?;
    println!("wrote {}", config.display());
    let config = canonical(&config)?;
    let generated = generator::run(&config, &[])?;
    let version = match installed {
        Some(_) => {
            format!("\"tailwind_version\" is {version}, from node_modules: change it if your build uses another")
        }
        None => format!("set \"tailwind_version\" to the Tailwind your build uses (now {version})"),
    };
    let fix = if generated { "" } else { "- fix the error above, then run `cargo tw manifest`\n  " };
    println!(
        "\nnext:\n  \
         {fix}- {version}\n  \
         - other CSS loaded beside Tailwind (an existing stylesheet)? list the compiled file in \"legacy\", \
         so `tw!` reports the classes it changes\n  \
         - add `tailwind-typed` to your crates (features = [\"dioxus\"] for rsx)\n  \
         - in CI: `cargo tw check`"
    );
    Ok(generated)
}

/// The version of the `tailwindcss` package installed for `dir`: the nearest
/// `node_modules/tailwindcss` in `dir` or its parents, if it is Tailwind 4.
fn installed_tailwind(dir: &Path) -> Option<String> {
    let package = dir.ancestors().map(|d| d.join("node_modules/tailwindcss/package.json")).find(|p| p.is_file())?;
    let package: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(package).ok()?).ok()?;
    package["version"].as_str().filter(|v| v.starts_with("4.")).map(str::to_string)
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
    /// The dependency is a later release of the same line, which reads the
    /// manifest this cargo-tw writes (or they differ only in a pre-release tag).
    ToolOlder,
    /// The dependency is an earlier release of the same line, which may not
    /// read the manifest this cargo-tw writes (0.2.0 doesn't read 0.2.1's).
    ToolNewer,
    Incompatible,
}

/// A version's release line: `major`, or `0.minor` before 1.0. Within one
/// line, the newer reads the manifest of the older.
fn release_line(version: &str) -> (&str, &str) {
    let mut parts = version.split('.');
    let major = parts.next().unwrap_or_default();
    let minor = parts.next().unwrap_or_default();
    (major, if major == "0" { minor } else { "" })
}

fn compare_versions(ours: &str, theirs: &str) -> Versions {
    // `0.2.1-rc.1` counts as `0.2.1`: a pre-release is not told from its release.
    let numbers = |v: &str| v.split(['.', '-', '+']).map_while(|n| n.parse::<u64>().ok()).collect::<Vec<_>>();
    if ours == theirs {
        Versions::Same
    } else if release_line(ours) != release_line(theirs) {
        Versions::Incompatible
    } else if numbers(ours) > numbers(theirs) {
        Versions::ToolNewer
    } else {
        Versions::ToolOlder
    }
}

/// Whether the `tailwind-typed` the project builds with (in the nearest
/// `Cargo.lock`) goes with this cargo-tw: the macro reads the manifest this
/// tool writes, so they are released together. It is `tailwind-typed-core`
/// that reads it, and `tailwind-typed` 0.2.1 and older take any later patch
/// of it, so that is the version compared. No lockfile or no such dependency:
/// nothing to compare.
fn versions_match(project: &Project) -> bool {
    const READER: &str = "tailwind-typed-core";
    let ours = env!("CARGO_PKG_VERSION");
    let Some(lock) = project.root.ancestors().map(|d| d.join("Cargo.lock")).find(|p| p.is_file()) else { return true };
    let shown = project.rel(&lock);
    let Ok(text) = std::fs::read_to_string(&lock) else { return true };
    let mut ok = true;
    for theirs in locked_versions(&text, READER) {
        match compare_versions(ours, theirs) {
            Versions::Same => {}
            Versions::ToolOlder => {
                eprintln!("warning: {shown} has {READER} {theirs}, this is cargo-tw {ours}; install the same version")
            }
            Versions::ToolNewer => {
                eprintln!(
                    "error: {shown} has {READER} {theirs}, which may not read the manifest this cargo-tw {ours} \
                     writes: update tailwind-typed, or install cargo-tw {theirs} (`cargo install cargo-tw@{theirs}`)"
                );
                ok = false;
            }
            Versions::Incompatible => {
                eprintln!(
                    "error: {shown} has {READER} {theirs}, but this is cargo-tw {ours}. They are released \
                     together: install cargo-tw {theirs} (`cargo install cargo-tw@{theirs}`), or update tailwind-typed"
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
fn check_all(project: &Project) -> Result<bool, String> {
    let config = &project.config;
    let cfg = read_config(config)?;
    let mut ok = versions_match(project);
    ok &= generator::run(config, &["--check"])?;
    ok &= fmt(project, true)?;
    if has_inline(&cfg) {
        ok &= inline(project, true)?;
    }
    if cfg.get("lint").and_then(|v| v.as_bool()) == Some(true) {
        ok &= lint(project)?;
    }
    if let Some(metadata) = cargo_metadata(&project.root) {
        let found = compiled_elsewhere(&metadata, &project.config);
        for found in found.iter().filter(|found| project.first_of(&found.projects)) {
            ok = false;
            let list = |paths: &[PathBuf]| paths.iter().map(|p| project.rel(p)).collect::<Vec<_>>().join(" and ");
            // An app's stylesheet says more than its project's config.
            let css = |config: &PathBuf| {
                let input = read_config(config).ok().and_then(|cfg| Some(cfg.get("input")?.as_str()?.to_string()));
                input.map_or_else(|| project.rel(config), |i| project.rel(&project::config_path(config, &i)))
            };
            let apps: Vec<_> =
                found.apps.iter().map(|(app, config)| format!("`{app}` (CSS from {})", css(config))).collect();
            // The link that fixes it, unless the crate's directory is a project's own.
            let own = found.dir.join(CONFIG_FILE);
            let fix = if found.projects.contains(&own) {
                String::new()
            } else {
                let mut all = found.projects.clone();
                for (_, config) in &found.apps {
                    if !all.contains(config) {
                        all.push(config.clone());
                    }
                }
                let dirs: Vec<String> = all
                    .iter()
                    .map(|c| rel(&found.dir, c.parent().expect("a file has a parent")).replace('\\', "/"))
                    .collect();
                format!(
                    ". Check the crate against each: put {} in {}",
                    serde_json::json!({ "project": dirs }),
                    project.rel(&own)
                )
            };
            eprintln!(
                "error: `{}` is checked against {} only, but {} {} it too, and that CSS may lack a class the \
                 crate uses{fix}. An app that ships the CSS of the crate's project instead (a server for it) \
                 belongs to that project: link the app's directory to it",
                found.krate,
                list(&found.projects),
                apps.join(" and "),
                if apps.len() == 1 { "compiles" } else { "compile" },
            );
        }
    }
    Ok(ok)
}

/// A crate that an app of another project compiles too.
#[derive(Debug, PartialEq)]
struct Elsewhere {
    krate: String,
    /// The crate's directory.
    dir: PathBuf,
    /// The configs of the projects it is checked against.
    projects: Vec<PathBuf>,
    /// Those apps, each with the config of its project.
    apps: Vec<(String, PathBuf)>,
}

/// The crates checked against the project `config` (canonical) that an app
/// compiles without being one of the crate's projects: the app's CSS may lack
/// a class that the crate was allowed to use. An app is a package with a
/// binary or `cdylib` target. A crate project whose directory is above the
/// app's project is what every app under it shares, so that is fine. `metadata` is
/// `cargo metadata --no-deps`: the workspace's packages with their declared
/// dependencies (every normal one counts, optional or not).
fn compiled_elsewhere(metadata: &serde_json::Value, config: &Path) -> Vec<Elsewhere> {
    struct Package<'a> {
        name: &'a str,
        dir: PathBuf,
        /// Directories of its normal path dependencies.
        deps: Vec<PathBuf>,
        app: bool,
        uses_tw: bool,
        /// Its projects' configs.
        projects: Vec<PathBuf>,
    }
    let packages: Vec<Package> = metadata["packages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|p| {
            let dir = canonical(Path::new(p["manifest_path"].as_str()?).parent()?).ok()?;
            let deps = p["dependencies"].as_array()?;
            let kinds = |t: &serde_json::Value| {
                t["kind"].as_array().is_some_and(|k| k.iter().any(|k| k == "bin" || k == "cdylib"))
            };
            let projects = project::projects_of(&dir).unwrap_or_default();
            Some(Package {
                name: p["name"].as_str()?,
                deps: deps
                    .iter()
                    .filter(|d| d["kind"].is_null())
                    .filter_map(|d| canonical(Path::new(d["path"].as_str()?)).ok())
                    .collect(),
                app: p["targets"].as_array().is_some_and(|t| t.iter().any(kinds)),
                uses_tw: deps.iter().any(|d| d["name"] == "tailwind-typed"),
                projects: projects.into_iter().filter_map(|p| canonical(&p.config?).ok()).collect(),
                dir,
            })
        })
        .collect();
    let mut found: Vec<Elsewhere> = Vec::new();
    for app in packages.iter().filter(|p| p.app) {
        // Everything the app compiles, through path dependencies.
        let mut reached: Vec<&Package> = vec![app];
        let mut at = 0;
        while let Some(package) = reached.get(at).copied() {
            at += 1;
            for dep in packages.iter().filter(|d| package.deps.contains(&d.dir)) {
                if !reached.iter().any(|r| r.dir == dep.dir) {
                    reached.push(dep);
                }
            }
        }
        for krate in reached.into_iter().filter(|k| k.uses_tw && k.projects.iter().any(|p| p == config)) {
            // The app's CSS has the classes of a project that is the app's, or above it.
            let covers = |app_config: &PathBuf| {
                let app_dir = app_config.parent().expect("a file has a parent");
                krate.projects.iter().any(|p| p.parent().is_some_and(|dir| app_dir.starts_with(dir)))
            };
            for other in app.projects.iter().filter(|c| !covers(c)) {
                let entry = (app.name.to_string(), other.clone());
                match found.iter_mut().find(|f| f.dir == krate.dir) {
                    Some(f) => f.apps.push(entry),
                    None => found.push(Elsewhere {
                        krate: krate.name.to_string(),
                        dir: krate.dir.clone(),
                        projects: krate.projects.clone(),
                        apps: vec![entry],
                    }),
                }
            }
        }
    }
    for f in &mut found {
        f.apps.sort();
    }
    found.sort_by(|a, b| a.krate.cmp(&b.krate));
    found
}

#[cfg(test)]
mod tests {
    use super::{compare_versions, locked_versions, parse_args, runs, tw_import_at, wrappable, Args, Cli, Versions};

    /// A fresh directory tree: `files` are (path, content). Canonical.
    fn tree(name: &str, files: &[(&str, &str)]) -> std::path::PathBuf {
        let root = std::env::temp_dir().join(format!("cargo-tw-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (path, content) in files {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }
        super::canonical(&root).unwrap()
    }

    #[test]
    fn a_project_has_its_directory_and_what_links_to_it() {
        let root = tree(
            "projects",
            &[
                ("Cargo.toml", "[workspace]\nmembers = []\n"),
                ("tailwind-typed.json", "{}"),
                ("src/lib.rs", ""),
                // a nested config is another project
                ("app/tailwind-typed.json", "{}"),
                ("app/src/lib.rs", ""),
                // crates that are compiled into the app only
                ("pages/tailwind-typed.json", r#"{ "project": "../app" }"#),
                ("pages/cart/src/lib.rs", ""),
                ("other/tailwind-typed.json", r#"{ "project": "../elsewhere" }"#),
                // compiled into the app and into what everything shares
                ("pages/shared/tailwind-typed.json", r#"{ "project": ["../../app", "../.."] }"#),
                ("pages/shared/src/lib.rs", ""),
            ],
        );
        // As run in the workspace root.
        let project = |config: &str| super::Project {
            cwd: root.clone(),
            ..super::Project::new(root.join(config), true, &[root.join(config)]).unwrap()
        };
        let names = |p: &super::Project, files: Vec<std::path::PathBuf>| -> Vec<String> {
            files.iter().map(|f| p.rel(f).replace('\\', "/")).collect()
        };
        let top = project("tailwind-typed.json");
        assert_eq!(names(&top, top.sources(&["rs"])), ["pages/shared/src/lib.rs", "src/lib.rs"]);
        assert_eq!(
            names(&top, top.files(&["rs"], true)),
            ["app/src/lib.rs", "pages/cart/src/lib.rs", "pages/shared/src/lib.rs", "src/lib.rs"]
        );
        // The app, from its own directory: its files and the linked crates'.
        let app = project("app/tailwind-typed.json");
        let (app_config, top_config) = (root.join("app/tailwind-typed.json"), root.join("tailwind-typed.json"));
        assert_eq!(
            app.linked,
            [
                (root.join("pages"), vec![app_config.clone()]),
                (root.join("pages/shared"), vec![app_config.clone(), top_config.clone()]),
            ]
        );
        assert_eq!(
            names(&app, app.sources(&["rs"])),
            ["app/src/lib.rs", "pages/cart/src/lib.rs", "pages/shared/src/lib.rs"]
        );
        // A file is checked against its project, or against each project of its link.
        let both = [app_config.clone(), top_config.clone()];
        assert_eq!(app.projects_of(&root.join("app/src/lib.rs")), std::slice::from_ref(&app_config));
        assert_eq!(app.projects_of(&root.join("pages/cart/src/lib.rs")), std::slice::from_ref(&app_config));
        assert_eq!(app.projects_of(&root.join("pages/shared/src/lib.rs")), both);
        assert_eq!(top.projects_of(&root.join("pages/shared/src/lib.rs")), both);
        assert_eq!(top.projects_of(&root.join("src/lib.rs")), std::slice::from_ref(&top_config));
        // A project run on its own reports all its sources. With the other
        // project of a shared crate in the run, the crate's first one does.
        let shared = root.join("pages/shared/src/lib.rs");
        assert!(app.reports(&shared) && top.reports(&shared));
        assert_eq!(top.reported_elsewhere().count(), 0);
        let all =
            |config: &str| super::Project { run: vec![top_config.clone(), app_config.clone()], ..project(config) };
        let (app, top) = (all("app/tailwind-typed.json"), all("tailwind-typed.json"));
        assert!(app.reports(&shared) && !top.reports(&shared));
        assert!(app.reports(&root.join("pages/cart/src/lib.rs")) && top.reports(&root.join("src/lib.rs")));
        assert_eq!(top.reported_elsewhere().collect::<Vec<_>>(), [(&root.join("pages/shared"), &app_config)]);
        assert_eq!(app.reported_elsewhere().count(), 0);
        // Run inside a linked crate: files are named as seen from there.
        let inside = super::Project { cwd: root.join("pages/cart"), ..project("app/tailwind-typed.json") };
        assert_eq!(
            names(&inside, inside.sources(&["rs"])),
            ["../../app/src/lib.rs", "src/lib.rs", "../shared/src/lib.rs"]
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn finds_crates_that_another_app_compiles_too() {
        let root = tree(
            "elsewhere",
            &[
                ("tailwind-typed.json", "{}"),
                ("ui/src/lib.rs", ""),
                ("apps/shop/tailwind-typed.json", "{}"),
                ("apps/shop/src/main.rs", ""),
                ("apps/admin/tailwind-typed.json", "{}"),
                ("apps/admin/src/main.rs", ""),
                ("apps/docs/src/main.rs", ""),
                // a binary that ships the shop's CSS
                ("apps/server/tailwind-typed.json", r#"{ "project": "../shop" }"#),
                ("apps/server/src/main.rs", ""),
                ("pages/tailwind-typed.json", r#"{ "project": "../apps/shop" }"#),
                ("pages/cart/src/lib.rs", ""),
                ("pages/summary/src/lib.rs", ""),
                ("pages/plain/src/lib.rs", ""),
                // linked to both apps that compile it
                ("pages/login/tailwind-typed.json", r#"{ "project": ["../../apps/shop", "../../apps/admin"] }"#),
                ("pages/login/src/lib.rs", ""),
                ("feature/src/lib.rs", ""),
            ],
        );
        let package = |name: &str, dir: &str, kind: &str, deps: &[&str]| {
            let dep = |d: &&str| match d.strip_prefix("dev:") {
                Some(d) => serde_json::json!({ "name": d, "kind": "dev", "path": root.join(d) }),
                None if *d == "tailwind-typed" => serde_json::json!({ "name": d, "kind": null }),
                None => serde_json::json!({ "name": d, "kind": null, "path": root.join(d) }),
            };
            serde_json::json!({
                "name": name,
                "manifest_path": root.join(dir).join("Cargo.toml"),
                "targets": [{ "kind": [kind] }],
                "dependencies": deps.iter().map(dep).collect::<Vec<_>>(),
            })
        };
        let metadata = serde_json::json!({ "packages": [
            package("ui", "ui", "lib", &["tailwind-typed"]),
            package("cart", "pages/cart", "lib", &["tailwind-typed", "ui"]),
            package("summary", "pages/summary", "lib", &["tailwind-typed"]),
            package("plain", "pages/plain", "lib", &[]),
            package("login", "pages/login", "lib", &["tailwind-typed"]),
            // a shared crate that pulls in a shop page
            package("feature", "feature", "lib", &["tailwind-typed", "pages/summary", "pages/plain"]),
            package("shop", "apps/shop", "bin", &["tailwind-typed", "pages/cart", "pages/summary", "pages/login", "feature"]),
            package("admin", "apps/admin", "cdylib", &["tailwind-typed", "pages/login", "feature", "dev:pages/cart"]),
            // an app of the root project
            package("docs", "apps/docs", "bin", &["tailwind-typed", "pages/summary", "pages/login", "ui"]),
            package("server", "apps/server", "bin", &["pages/cart", "pages/summary"]),
        ]});
        let found = |config: &str| super::compiled_elsewhere(&metadata, &root.join(config));
        let config = |dir: &str| root.join(dir).join("tailwind-typed.json");
        // `summary` is linked to the shop, but admin (through `feature`) and
        // docs compile it; `cart` is only a dev-dependency of admin, and
        // `plain` has no `tw!`. `login` is linked to both shop and admin, but
        // docs compiles it too. `server` is linked to the shop, so it is fine.
        assert_eq!(
            found("apps/shop/tailwind-typed.json"),
            [
                super::Elsewhere {
                    krate: "login".into(),
                    dir: root.join("pages/login"),
                    projects: vec![config("apps/shop"), config("apps/admin")],
                    apps: vec![("docs".into(), config(""))],
                },
                super::Elsewhere {
                    krate: "summary".into(),
                    dir: root.join("pages/summary"),
                    projects: vec![config("apps/shop")],
                    apps: vec![("admin".into(), config("apps/admin")), ("docs".into(), config(""))],
                },
            ]
        );
        // A crate of several projects is reported for each of them.
        assert_eq!(
            found("apps/admin/tailwind-typed.json"),
            [super::Elsewhere {
                krate: "login".into(),
                dir: root.join("pages/login"),
                projects: vec![config("apps/shop"), config("apps/admin")],
                apps: vec![("docs".into(), config(""))],
            }]
        );
        // What the root project checks is shared by the apps under it.
        assert_eq!(found("tailwind-typed.json"), []);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn finds_the_crates_that_lack_the_dependency() {
        let root = tree(
            "deps",
            &[("a/src/lib.rs", ""), ("a/nested/src/lib.rs", ""), ("b/src/x.rs", ""), ("c/src/lib.rs", "")],
        );
        let package = |name: &str, dir: &str, deps: &[&str]| {
            serde_json::json!({
                "name": name,
                "manifest_path": root.join(dir).join("Cargo.toml"),
                "dependencies": deps.iter().map(|d| serde_json::json!({ "name": d, "kind": null })).collect::<Vec<_>>(),
            })
        };
        let metadata = serde_json::json!({ "packages": [
            package("a", "a", &["serde"]),
            package("nested", "a/nested", &["tailwind-typed"]),
            package("b", "b", &["tailwind-typed", "serde"]),
            package("c", "c", &[]),
            package("untouched", "d", &[]),
        ]});
        let files: Vec<_> =
            ["a/src/lib.rs", "a/nested/src/lib.rs", "b/src/x.rs", "c/src/lib.rs", "c/src/lib.rs", "loose.rs"]
                .iter()
                .map(|f| root.join(f))
                .collect();
        assert_eq!(
            super::without_dependency(&metadata, &files),
            [("a".to_string(), root.join("a/Cargo.toml")), ("c".to_string(), root.join("c/Cargo.toml"))]
        );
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
        assert_eq!(compare_versions("0.1.0", "0.1.3"), Versions::ToolOlder);
        assert_eq!(compare_versions("0.1.3", "0.1.0"), Versions::ToolNewer);
        assert_eq!(compare_versions("0.1.10", "0.1.9"), Versions::ToolNewer);
        assert_eq!(compare_versions("0.1.3", "0.1.3-rc.1"), Versions::ToolOlder);
        assert_eq!(compare_versions("0.1.3-rc.1", "0.1.3"), Versions::ToolOlder);
        assert_eq!(compare_versions("0.1.4-rc.1", "0.1.3"), Versions::ToolNewer);
        assert_eq!(compare_versions("0.1.0", "0.2.0"), Versions::Incompatible);
        assert_eq!(compare_versions("1.2.0", "1.4.1"), Versions::ToolOlder);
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
        assert_eq!(parse("tw check --all"), Ok(Cli::Run(Args { all: true, ..run("check") })));
        assert_eq!(parse("--all fmt --check"), Ok(Cli::Run(Args { all: true, check: true, ..run("fmt") })));
    }

    #[test]
    fn rejects_what_a_command_does_not_take() {
        let err = |line: &str| parse(line).unwrap_err();
        assert_eq!(err("tw fmt --chekc"), "unknown flag `--chekc`");
        assert_eq!(err("lint --check"), "`cargo tw lint` doesn't take `--check`");
        assert_eq!(err("fmt --report"), "`cargo tw fmt` doesn't take `--report`");
        assert_eq!(err("init --all"), "`cargo tw init` doesn't take `--all`");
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
