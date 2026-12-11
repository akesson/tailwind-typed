//! `cargo tw`: project tools for tailwind-typed.
//!
//! ```text
//! cargo tw init [--input <css>]           write tailwind-typed.json and generate the manifest
//! cargo tw manifest [--check] [--report]  generate / verify tw-manifest.json (needs Node)
//! cargo tw fmt [--check]                  sort classes in `tw!`/`tw_fmt!`/`#[tw]` literals (needs Node)
//! cargo tw inline [--check]               write @source inline(…) with every checked class
//! cargo tw lint                           list rsx `class:` strings nothing checks
//! cargo tw migrate [--check]              wrap the rsx `class:` strings that pass the check in `tw!`
//! cargo tw verify [--fix]                 check every `tw!`/`tw_fmt!`/`#[tw]` literal as the macros do, without compiling
//! cargo tw dead                           legacy CSS classes no source mentions (needs Node)
//! cargo tw check                          `manifest`, `fmt` and `inline` with `--check`, `verify`, plus `lint` if enabled: for CI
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

mod config;
mod generator;
mod literals;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use tailwind_typed_core::project::{self, CONFIG_FILE};

use config::Config;
use generator::Generator;
use literals::{Source, Span};

const USAGE: &str = "\
usage: cargo tw <command> [--config <tailwind-typed.json>]

commands:
  init [--input <css>]           write tailwind-typed.json and generate the manifest
  manifest [--check] [--report]  generate / verify tw-manifest.json (needs Node)
  fmt [--check]                  sort classes in `tw!`/`tw_fmt!`/`#[tw]` literals (needs Node)
  inline [--check]               write @source inline(…) with every checked class
  lint                           list rsx `class:` strings nothing checks
  migrate [--check]              wrap the rsx `class:` strings that pass the check in `tw!`
  verify [--fix]                 check every `tw!`/`tw_fmt!`/`#[tw]` literal as the macros
                                 do, without compiling; `--fix` writes the one class an
                                 arbitrary value is named by
  dead                           legacy CSS classes no source mentions (needs Node)
  check                          `manifest`, `fmt` and `inline` with `--check`, `verify`,
                                 plus `lint` if enabled: for CI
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
    /// `init`: it writes a config, where the other commands run for the
    /// projects of one.
    Init {
        config: Option<PathBuf>,
        input: Option<PathBuf>,
    },
    Run(Args),
}

/// A command with what it runs for.
#[derive(Debug, PartialEq)]
struct Args {
    command: Command,
    config: Option<PathBuf>,
    all: bool,
}

/// A command that runs for a project, with its flags.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Command {
    Manifest { check: bool, report: bool },
    Fmt { check: bool },
    Inline { check: bool },
    Lint,
    Migrate { check: bool },
    Verify { fix: bool },
    Dead,
    Check,
    Install,
}

impl Command {
    /// The command called `name`, without flags. `init` is not one of these ([`Cli::Init`]).
    fn named(name: &str) -> Option<Command> {
        Some(match name {
            "manifest" => Command::Manifest { check: false, report: false },
            "fmt" => Command::Fmt { check: false },
            "inline" => Command::Inline { check: false },
            "lint" => Command::Lint,
            "migrate" => Command::Migrate { check: false },
            "verify" => Command::Verify { fix: false },
            "dead" => Command::Dead,
            "check" => Command::Check,
            "install" => Command::Install,
            _ => return None,
        })
    }

    /// Sets `flag` (`--check`, `--report` or `--fix`); `false` if the command doesn't take it.
    fn set(&mut self, flag: &str) -> bool {
        match (self, flag) {
            (
                Command::Manifest { check, .. }
                | Command::Fmt { check }
                | Command::Inline { check }
                | Command::Migrate { check },
                "--check",
            ) => *check = true,
            (Command::Manifest { report, .. }, "--report") => *report = true,
            (Command::Verify { fix }, "--fix") => *fix = true,
            _ => return false,
        }
        true
    }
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
    // The command's name, with the command unless it is `init`.
    let mut named: Option<(&str, Option<Command>)> = None;
    let (mut config, mut input, mut all) = (None, None, false);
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
            flag @ ("--input" | "--check" | "--report" | "--fix") => {
                let Some((name, command)) = &mut named else {
                    return Err(format!("`{flag}` before the command; it goes after it"));
                };
                let taken = match (flag, command) {
                    ("--input", None) => {
                        value("--input", &mut input)?;
                        true
                    }
                    (_, Some(command)) => command.set(flag),
                    (_, None) => false,
                };
                if !taken {
                    return Err(format!("`cargo tw {name}` doesn't take `{flag}`"));
                }
            }
            a if a.starts_with('-') => return Err(format!("unknown flag `{a}`")),
            name if named.is_none() => {
                let command = match name {
                    "init" => None,
                    _ => Some(Command::named(name).ok_or_else(|| format!("unknown command `{name}`"))?),
                };
                named = Some((name, command));
            }
            a => return Err(format!("unexpected argument `{a}`")),
        }
    }
    match named.ok_or("no command given")?.1 {
        None if all => Err("`cargo tw init` doesn't take `--all`".into()),
        None => Ok(Cli::Init { config, input }),
        Some(command) => Ok(Cli::Run(Args { command, config, all })),
    }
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
    let done = match parse_args(&args) {
        Ok(Cli::Help) => {
            println!("{USAGE}");
            return ExitCode::SUCCESS;
        }
        Ok(Cli::Version) => {
            println!("cargo-tw {}", env!("CARGO_PKG_VERSION"));
            return ExitCode::SUCCESS;
        }
        Ok(Cli::Init { config, input }) => init(config, input),
        Ok(Cli::Run(args)) => run(args),
        Err(e) => {
            eprintln!("error: {e}\n\n{USAGE}");
            return ExitCode::from(2);
        }
    };
    match done {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn run(args: Args) -> Result<bool, String> {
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
    let several = args.all || run.len() > 1;
    let project = || {
        // With `--all`, a broken link is already reported.
        let project = Project::new(config.to_path_buf(), !args.all, run)?;
        if matches!(
            args.command,
            Command::Fmt { .. } | Command::Lint | Command::Migrate { .. } | Command::Verify { .. } | Command::Check
        ) {
            for (dir, first) in project.reported_elsewhere() {
                println!("{} is covered under {}", project.rel(dir), project.rel(first));
            }
        }
        Ok::<_, String>(project)
    };
    match args.command {
        Command::Manifest { check, report } => Generator::of(config).manifest(check, report),
        Command::Install => {
            println!("the generator is installed in {}", Generator::of(config).install()?.display());
            Ok(true)
        }
        Command::Fmt { check } => fmt(&project()?, check),
        Command::Inline { check } => {
            let project = project()?;
            // Not every project of a workspace writes an inline file.
            if several && project.settings.inline.is_none() {
                println!("no \"inline\" in this config: nothing to write");
                return Ok(true);
            }
            inline(&project, check)
        }
        Command::Lint => lint(&project()?),
        Command::Migrate { check } => migrate(&project()?, check),
        Command::Verify { fix } => verify(&project()?, fix),
        Command::Dead => dead(&project()?),
        Command::Check => check_all(&project()?),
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
    /// What the config says.
    settings: Config,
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
        let settings = Config::read(&config)?;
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
        Ok(Project { config, settings, root, linked, run: run.to_vec(), cwd: cwd() })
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

    /// The project's `.rs` files that have class literals. A file that is
    /// not UTF-8 or doesn't lex is skipped with a warning.
    fn literal_files(&self) -> Vec<Source> {
        let mut out = Vec::new();
        for path in self.sources(&["rs"]) {
            let shown = path.display().to_string();
            match Source::read(path) {
                Ok(source) => out.extend(source),
                Err(e) => eprintln!("warning: skipping {shown}: {e}"),
            }
        }
        out
    }

    /// Every class written in a `tw!`/`tw_fmt!`/`#[tw]` literal: what the macros check.
    fn checked_classes(&self) -> BTreeSet<String> {
        let mut classes = BTreeSet::new();
        for file in self.literal_files() {
            for l in &file.literals {
                let Some(value) = literals::value(l.span.of(&file.text)) else { continue };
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

/// Runs `cargo` with `args` in `dir`: its stdout, if it succeeded.
fn cargo(dir: &Path, args: &[&str]) -> Option<Vec<u8>> {
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let out = std::process::Command::new(cargo)
        .args(args)
        .current_dir(dir)
        .stderr(std::process::Stdio::null())
        .output()
        .ok()?;
    out.status.success().then_some(out.stdout)
}

/// The root of the Cargo workspace that `dir` is in, if it is in one.
fn workspace_root(dir: &Path) -> Option<PathBuf> {
    let out = cargo(dir, &["locate-project", "--workspace", "--message-format", "plain"])?;
    canonical(Path::new(String::from_utf8(out).ok()?.trim()).parent()?).ok()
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

/// Where the class literals are in each of `files` that has some. A file
/// that is not UTF-8 or doesn't lex is left out with a warning: its literals
/// then count as plain strings.
fn ranges_of(files: &[String]) -> BTreeMap<&str, Vec<Span>> {
    let mut out = BTreeMap::new();
    for file in files {
        match Source::read(PathBuf::from(file)) {
            Ok(Some(source)) => {
                out.insert(file.as_str(), source.literals.iter().map(|l| l.span).collect());
            }
            // No literals, or gone since the generator listed it.
            Ok(None) => {}
            Err(e) => eprintln!("warning: {file} {e}, so its tw! literals are read as plain strings"),
        }
    }
    out
}

/// `p` as seen from the directory `from`, with `..` when it is outside.
fn rel(from: &Path, p: &Path) -> String {
    project::relative(from, p).to_string_lossy().into_owned()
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
    let mut by_config: BTreeMap<&PathBuf, Vec<Source>> = BTreeMap::new();
    for file in project.literal_files().into_iter().filter(|file| project.reports(&file.path)) {
        by_config.entry(&project.projects_of(&file.path)[0]).or_default().push(file);
    }
    let (mut changed, mut skipped) = (0, 0);
    for (config, files) in &by_config {
        // (file, where its content is, runs, placeholders) for every editable literal
        let mut found = Vec::new();
        for (fi, file) in files.iter().enumerate() {
            for l in &file.literals {
                let (open, content, close) = literals::split_delimiters(l.span.of(&file.text));
                match runs(content, open.starts_with('r'), l.format) {
                    Some((runs, placeholders)) => {
                        let inside = Span { start: l.span.start + open.len(), end: l.span.end - close.len() };
                        found.push((fi, inside, runs, placeholders))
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
        let mut sorted = Generator::of(config).order(&lists)?.into_iter();

        // Per file: where a literal's content is, and its new content.
        let mut changes: Vec<Vec<(Span, String)>> = vec![Vec::new(); files.len()];
        for (fi, inside, runs, placeholders) in found {
            let mut new = String::new();
            for (i, run) in runs.iter().enumerate() {
                new.push_str(&put_back(run, &sorted.next().expect("a list for each run")));
                new.push_str(placeholders.get(i).copied().unwrap_or(""));
            }
            if new != inside.of(&files[fi].text) {
                changes[fi].push((inside, new));
            }
        }
        for (file, list) in files.iter().zip(changes) {
            if list.is_empty() {
                continue;
            }
            changed += list.len();
            if check {
                for (inside, new) in &list {
                    eprintln!(
                        "{}:{}: not in Tailwind order; expected \"{new}\"",
                        project.rel(&file.path),
                        inside.line(&file.text)
                    );
                }
                continue;
            }
            std::fs::write(&file.path, Span::rewrite(&file.text, &list)).map_err(at(&file.path))?;
            println!("sorted {} literal(s) in {}", list.len(), project.rel(&file.path));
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

/// Writes the config's `inline` file: `@source inline("…")` with every class
/// the macros checked. With `@source not` for the `.rs` files in the Tailwind
/// input, Tailwind then generates exactly those classes and nothing for words
/// in legacy class strings.
fn inline(project: &Project, check: bool) -> Result<bool, String> {
    let out =
        project.settings.inline.as_ref().ok_or("set \"inline\": \"path/to/tw-inline.css\" in tailwind-typed.json")?;
    let classes = project.checked_classes();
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
    if std::fs::read_to_string(out).is_ok_and(|current| current == css) {
        println!("{} is up to date ({} classes)", project.rel(out), classes.len());
        return Ok(true);
    }
    if check {
        eprintln!("{} is stale; run `cargo tw inline`", project.rel(out));
        return Ok(false);
    }
    std::fs::write(out, css).map_err(at(out))?;
    println!("wrote {} ({} classes)", project.rel(out), classes.len());
    Ok(true)
}

// ---------------------------------------------------------------------------

/// Legacy CSS classes that no source file spells out, outside tw! literals.
fn dead(project: &Project) -> Result<bool, String> {
    let legacy = Generator::of(&project.config).legacy_classes()?;
    let mut unused: std::collections::HashSet<&str> = legacy.iter().map(String::as_str).collect();
    // Legacy classes the manifest lets tw! literals use (`allow_legacy_classes`).
    let in_tw: std::collections::HashSet<String> =
        project.settings.load_manifest()?.map(|m| m.legacy_classes.into_iter().collect()).unwrap_or_default();
    // Anywhere under the root, nested projects included: a use is a use.
    for path in project.files(&["rs", "html", "js", "mjs", "ts", "jsx", "tsx"], true) {
        let Ok(mut src) = std::fs::read_to_string(&path) else { continue };
        if path.extension().is_some_and(|e| e == "rs") {
            // Inside tw! literals a class is a Tailwind use, not a legacy one,
            // unless it's a legacy class Tailwind doesn't know.
            if let Ok(lits) = literals::find(&src) {
                for l in lits.iter().rev() {
                    if !in_tw.is_empty() {
                        for class in literals::value(l.span.of(&src)).unwrap_or_default().split_whitespace() {
                            if in_tw.contains(class) {
                                unused.remove(class);
                            }
                        }
                    }
                    src.replace_range(l.span.start..l.span.end, &" ".repeat(l.span.end - l.span.start));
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
        let found: Vec<Span> = found
            .iter()
            .flat_map(|a| &a.literals)
            .copied()
            .filter(|r| literals::value(r.of(&src)).is_none_or(|v| !v.trim().is_empty()))
            .collect();
        for r in &found {
            println!("{}:{}: unchecked class string {}", project.rel(&path), r.line(&src), r.of(&src));
        }
        for call in &calls {
            println!("{}:{}: note: unchecked(…)", project.rel(&path), call.line(&src));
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

/// Whether one `class:` attribute's string literals (`attr`, spans of
/// `src`) can be wrapped in `tw!`: all of them or none, since wrapping only
/// some branches of `if a { "x" } else { "y" }` gives them different types.
/// `Err` has the reason each one is left as is. `error` is the check's first
/// message for a class list.
fn wrappable(src: &str, attr: &literals::Attribute, error: impl Fn(&str) -> Option<String>) -> Result<(), Vec<String>> {
    if let Some(why) = attr.unwrappable {
        return Err(attr.literals.iter().map(|r| format!("{}: {why}", r.of(src))).collect());
    }
    let attr = &attr.literals;
    let reasons: Vec<Option<String>> = attr
        .iter()
        .map(|r| {
            let token = r.of(src);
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
            why.unwrap_or_else(|| format!("{}: another string of this class attribute can't be wrapped", r.of(src)))
        })
        .collect())
}

/// What the macros would say about a class list of a literal.
struct Finding {
    /// Where to report it in the file: at the class, or at the literal when
    /// the list is not its text as written (a string inside a placeholder,
    /// escape sequences).
    start: usize,
    message: String,
    /// The class, for a finding reported at the literal.
    class: Option<String>,
    /// What `--fix` writes, where the class is in the file.
    edit: Option<(Span, String)>,
}

/// Every diagnostic the macros give the class lists of `file`'s literals,
/// against `projects` (each project's name and manifest).
fn literal_findings(file: &Source, projects: &[(&str, &tailwind_typed_core::Manifest)]) -> Vec<Finding> {
    use tailwind_typed_core::{check_class_list, check_classes_in, format::parse_format, Checked};
    let mut out = Vec::new();
    for l in &file.literals {
        let token = l.span.of(&file.text);
        let Some(value) = literals::value(token) else { continue };
        let (open, content, _) = literals::split_delimiters(token);
        // Offsets in `value` are offsets in the source when nothing was unescaped.
        let at = (open.starts_with('r') || !content.contains('\\')).then_some(l.span.start + open.len());
        // Checked as written: a string's value has `\n` for each `\r\n`, one
        // byte less, and `\r` is whitespace to the check too.
        let value = if at.is_some() { content.to_string() } else { value };
        let mut push = |at: Option<usize>, value: &str, checked: Checked| {
            out.extend(checked.diagnostics.into_iter().map(|d| match at {
                Some(at) => Finding {
                    start: at + d.start,
                    message: d.message,
                    class: None,
                    edit: d.fix.map(|fix| (Span { start: at + d.start, end: at + d.end }, fix)),
                },
                None => Finding {
                    start: l.span.start,
                    message: d.message,
                    class: Some(value[d.start..d.end].to_string()),
                    edit: None,
                },
            }))
        };
        if !l.format {
            // A class list in a `tw_fmt!` argument.
            push(at, &value, check_class_list(projects, &value));
            continue;
        }
        let parsed = match parse_format(&value) {
            Ok(parsed) => parsed,
            Err(d) => {
                push(at, &value, Checked { diagnostics: vec![d], keys: Vec::new() });
                continue;
            }
        };
        push(at, &value, check_classes_in(projects, &parsed.checked));
        // `{if full { "w-full" } else { "" }}`: the branches `tw_fmt!` checks.
        for ph in &parsed.placeholders {
            let Ok(e) = syn::parse_str::<syn::Expr>(&ph.inner) else { continue };
            for lit in tailwind_typed_core::tails::literals(&e) {
                let inner = lit.value();
                push(None, &inner, check_class_list(projects, &inner));
            }
        }
    }
    out
}

/// Checks the class lists of every `tw!`, `tw_fmt!` and `#[tw]` literal as the
/// macros do, and lists every diagnostic: a build stops at the first crate
/// with an error, and so doesn't check the crates that depend on it. With
/// `fix`, writes the class an arbitrary value is named by where there is one
/// (`h-[1rem]` → `h-4`), then lists what is left. What is checked when the
/// crate is built (a `{CONST}`'s classes, conflicts across `tw_fmt!` parts) is
/// not, nor are the placeholders themselves (a `tw!` one that is no const
/// path, a `tw_fmt!` argument that is missing or unused).
fn verify(project: &Project, fix: bool) -> Result<bool, String> {
    let (configs, mut manifests) = manifests(project)?;
    // As for the macros. Not for `migrate`: it is for one build, and a string
    // wrapped then fails the builds after it.
    if tailwind_typed_core::skip_collisions() {
        manifests.iter_mut().for_each(|(_, m)| m.collisions.clear());
    }
    let (mut fixed, mut errors) = (0, 0);
    for file in project.literal_files().into_iter().filter(|f| project.reports(&f.path)) {
        let of = projects_of(project, &configs, &manifests, &file.path);
        let mut findings = literal_findings(&file, &of);
        let edits: Vec<(Span, String)> = findings.iter().filter_map(|f| f.edit.clone()).collect();
        let mut file = file;
        if fix && !edits.is_empty() {
            let text = Span::rewrite(&file.text, &edits);
            std::fs::write(&file.path, &text).map_err(at(&file.path))?;
            println!("wrote {} class(es) in {}", edits.len(), project.rel(&file.path));
            fixed += edits.len();
            file = Source { path: file.path, literals: literals::find(&text)?, text };
            findings = literal_findings(&file, &of);
        }
        for f in &findings {
            let (line, column) = Span { start: f.start, end: f.start }.line_column(&file.text);
            let place = f.class.as_ref().map_or(String::new(), |class| format!(" (in `{class}`)"));
            let hint = if f.edit.is_some() { " (`cargo tw verify --fix` writes it)" } else { "" };
            eprintln!("{}:{line}:{column}: error: {}{place}{hint}", project.rel(&file.path), f.message);
        }
        errors += findings.len();
    }
    if fixed > 0 {
        println!("wrote {fixed} class(es) an arbitrary value is named by; run `cargo tw fmt` to sort them");
    }
    if errors == 0 {
        println!("all class literals pass the check");
        return Ok(true);
    }
    eprintln!("{errors} error(s) in class literals");
    Ok(false)
}

/// The names and manifests of the projects `file` is checked against, from
/// [`manifests`]'s.
fn projects_of<'a>(
    project: &Project,
    configs: &[PathBuf],
    manifests: &'a [Named],
    file: &Path,
) -> Vec<(&'a str, &'a tailwind_typed_core::Manifest)> {
    project_indexes(project, configs, file).into_iter().map(|i| (manifests[i].0.as_str(), &manifests[i].1)).collect()
}

/// [`projects_of`] as indexes into `configs`.
fn project_indexes(project: &Project, configs: &[PathBuf], file: &Path) -> Vec<usize> {
    project.projects_of(file).iter().filter_map(|c| configs.iter().position(|known| known == c)).collect()
}

/// A source file with rsx `class:` attributes, for `migrate`.
struct ClassFile {
    path: PathBuf,
    src: String,
    /// Its class attributes, and whether each can be wrapped.
    found: Vec<literals::Attribute>,
    verdicts: Vec<Result<(), Vec<String>>>,
    /// The projects it is checked against, as indexes into `migrate`'s configs.
    projects: Vec<usize>,
}

/// A project's name in messages, and its manifest.
type Named = (String, tailwind_typed_core::Manifest);

/// The check's first message for the class list `v` in the `projects` (indexes into `manifests`).
fn first_error(manifests: &[Named], projects: &[usize], v: &str) -> Option<String> {
    let of: Vec<_> = projects.iter().map(|&i| (manifests[i].0.as_str(), &manifests[i].1)).collect();
    tailwind_typed_core::check_classes_in(&of, v).diagnostics.first().map(|d| d.message.clone())
}

/// The projects a source file can be checked against: this one, and those
/// that share a linked crate with it (a class must pass in each of its
/// file's), with their manifests.
fn manifests(project: &Project) -> Result<(Vec<PathBuf>, Vec<Named>), String> {
    let mut configs = vec![project.config.clone()];
    for config in project.linked.iter().flat_map(|(_, configs)| configs) {
        if !configs.contains(config) {
            configs.push(config.clone());
        }
    }
    let mut manifests = Vec::new();
    for config in &configs {
        let name = project.rel(config);
        let manifest = Config::read(config)?
            .load_manifest()?
            .ok_or_else(|| format!("{name} has no manifest yet; run `cargo tw manifest` first"))?;
        manifests.push((name, manifest));
    }
    Ok((configs, manifests))
}

/// Rewrites rsx `class: "…"` strings that pass the check to `class: tw!("…")`
/// (in every branch of a conditional value), importing `tw` where the file
/// doesn't. Strings with `{…}` (rsx formatting) or that fail the check are
/// listed and left alone, with the other strings of their attribute.
fn migrate(project: &Project, check: bool) -> Result<bool, String> {
    let (configs, mut manifests) = manifests(project)?;
    let mut files = class_files(project, &configs, &manifests);
    keep_hazard_spellings(&configs, &mut manifests, &mut files)?;
    let (wrapped, left, edited) = wrap_class_strings(project, files, check)?;
    eprintln!("{wrapped} class string(s) {}, {left} left as is", if check { "can be wrapped" } else { "wrapped" });
    report_missing_dependency(project, edited, check);
    Ok(!(check && wrapped > 0))
}

/// The project's source files that have class attributes, each attribute with
/// whether the check lets it be wrapped.
fn class_files(project: &Project, configs: &[PathBuf], manifests: &[Named]) -> Vec<ClassFile> {
    let mut files = Vec::new();
    for path in project.sources(&["rs"]) {
        let Ok(src) = std::fs::read_to_string(&path) else { continue };
        if !src.contains("class") {
            continue;
        }
        let Ok((found, _)) = literals::raw_classes(&src) else { continue };
        let projects = project_indexes(project, configs, &path);
        let verdicts: Vec<_> =
            found.iter().map(|attr| wrappable(&src, attr, |v| first_error(manifests, &projects, v))).collect();
        files.push(ClassFile { path, src, found, verdicts, projects });
    }
    files
}

/// A plain string is a spelling Tailwind emits the class for; a wrapped one
/// is a checked use. So wrapping the last plain spelling of a class with an
/// emission hazard turns the hazard into an error in the next manifest: asks
/// each project's generator what the collisions are once the strings that
/// pass are wrapped, and leaves the strings that then fail.
fn keep_hazard_spellings(configs: &[PathBuf], manifests: &mut [Named], files: &mut [ClassFile]) -> Result<(), String> {
    // file -> the strings to wrap
    let mut wrapping = BTreeMap::new();
    // For each of `configs`: whether a string to wrap spells a class with an emission hazard there.
    let mut spelled = vec![false; configs.len()];
    for file in files.iter() {
        let ok = file.found.iter().zip(&file.verdicts).filter(|(_, v)| v.is_ok());
        let strings: Vec<Span> = ok.flat_map(|(attr, _)| &attr.literals).copied().collect();
        if strings.is_empty() {
            continue;
        }
        let classes: Vec<String> = strings.iter().filter_map(|r| literals::value(r.of(&file.src))).collect();
        for &i in &file.projects {
            let emission = &manifests[i].1.emission;
            spelled[i] |= classes.iter().flat_map(|v| v.split_whitespace()).any(|class| emission.contains_key(class));
        }
        wrapping.insert(file.path.to_string_lossy().into_owned(), strings);
    }
    if !spelled.contains(&true) {
        return Ok(());
    }
    for (i, config) in configs.iter().enumerate().filter(|(i, _)| spelled[*i]) {
        manifests[i].1.collisions = Generator::of(config).collisions_wrapping(&wrapping)?;
    }
    for file in files.iter_mut() {
        let wrapped_error = |v: &str| {
            first_error(manifests, &file.projects, v).map(|e| {
                format!(
                    "once the plain strings are wrapped, {e}. Fix the legacy rule, or list the class in \
                     \"allow_collisions\" and migrate again"
                )
            })
        };
        for (attr, verdict) in file.found.iter().zip(&mut file.verdicts) {
            if verdict.is_ok() {
                *verdict = wrappable(&file.src, attr, wrapped_error);
            }
        }
    }
    Ok(())
}

/// Wraps the strings that can be (with `check`, lists them) and lists the
/// others with why not: how many of each, and the files that are (or would
/// be) edited. The strings of a file that another project of this run reports
/// are wrapped and listed there.
fn wrap_class_strings(
    project: &Project,
    files: Vec<ClassFile>,
    check: bool,
) -> Result<(usize, usize, Vec<PathBuf>), String> {
    let (mut wrapped, mut left) = (0, 0);
    let mut edited = Vec::new();
    for ClassFile { path, src, found, verdicts, .. } in files.into_iter().filter(|file| project.reports(&file.path)) {
        let mut edits: Vec<(Span, String)> = Vec::new();
        for (attr, verdict) in found.iter().zip(verdicts) {
            match verdict {
                Ok(()) => {
                    for r in &attr.literals {
                        let token = r.of(&src);
                        if check {
                            println!("{}:{}: can be wrapped in tw!: {token}", project.rel(&path), r.line(&src));
                        }
                        edits.push((*r, format!("tw!({token})")));
                    }
                }
                Err(reasons) => {
                    for (r, why) in attr.literals.iter().zip(reasons) {
                        println!("{}:{}: left as is: {why}", project.rel(&path), r.line(&src));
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
        // In any order: an attribute's strings can surround another attribute
        // (an element inside a branch).
        let mut out = Span::rewrite(&src, &edits);
        // The import goes before every edit, so its offset holds in `out`.
        if let Some((at, line)) = tw_import_at(&src) {
            out.insert_str(at, line);
        }
        std::fs::write(&path, out).map_err(at(&path))?;
        println!("wrapped {} class string(s) in {}", edits.len(), project.rel(&path));
        edited.push(path);
    }
    Ok((wrapped, left, edited))
}

/// `tw!` needs the dependency: says which crates that use it (or will, once
/// the strings of `edited` are wrapped) can't name it yet.
fn report_missing_dependency(project: &Project, edited: Vec<PathBuf>, check: bool) {
    let mut using: Vec<PathBuf> = project.literal_files().into_iter().map(|file| file.path).collect();
    using.retain(|path| project.reports(path));
    using.extend(edited);
    let missing = Workspace::of(&project.root).map(|w| w.without_dependency(&using)).unwrap_or_default();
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
}

/// The crate that the macros come from.
const FACADE: &str = "tailwind-typed";

/// A package of a Cargo workspace.
struct Package {
    name: String,
    /// Its `Cargo.toml`, as cargo names it.
    manifest: PathBuf,
    /// Its directory (canonical).
    dir: PathBuf,
    /// The directories (canonical) of its normal path dependencies, optional or not.
    deps: Vec<PathBuf>,
    /// It has a binary or `cdylib` target.
    app: bool,
    /// It has a `tailwind-typed` dependency, of any kind.
    uses_tw: bool,
    /// The configs (canonical) of the projects its code is checked against.
    projects: Vec<PathBuf>,
}

/// The packages of a Cargo workspace (not their dependencies' packages), with
/// the dependencies they declare.
struct Workspace {
    packages: Vec<Package>,
}

impl Workspace {
    /// The workspace that `dir` is in, if cargo finds one.
    fn of(dir: &Path) -> Option<Workspace> {
        let out = cargo(dir, &["metadata", "--no-deps", "--format-version", "1"])?;
        Some(Workspace::parse(&serde_json::from_slice(&out).ok()?))
    }

    /// From the output of `cargo metadata --no-deps`.
    fn parse(metadata: &serde_json::Value) -> Workspace {
        let package = |p: &serde_json::Value| {
            let manifest = PathBuf::from(p["manifest_path"].as_str()?);
            let dir = canonical(manifest.parent()?).ok()?;
            let deps = p["dependencies"].as_array()?;
            let kinds = |t: &serde_json::Value| {
                t["kind"].as_array().is_some_and(|k| k.iter().any(|k| k == "bin" || k == "cdylib"))
            };
            let projects = project::projects_of(&dir).unwrap_or_default();
            Some(Package {
                name: p["name"].as_str()?.to_string(),
                deps: deps
                    .iter()
                    .filter(|d| d["kind"].is_null())
                    .filter_map(|d| canonical(Path::new(d["path"].as_str()?)).ok())
                    .collect(),
                app: p["targets"].as_array().is_some_and(|t| t.iter().any(kinds)),
                uses_tw: deps.iter().any(|d| d["name"] == FACADE),
                projects: projects.into_iter().filter_map(|p| canonical(&p.config?).ok()).collect(),
                manifest,
                dir,
            })
        };
        Workspace { packages: metadata["packages"].as_array().into_iter().flatten().filter_map(package).collect() }
    }

    /// The packages (name, `Cargo.toml`) that own one of `files` and have no
    /// `tailwind-typed` dependency of any kind. A file belongs to the package
    /// whose directory is nearest above it.
    fn without_dependency(&self, files: &[PathBuf]) -> Vec<(String, PathBuf)> {
        let mut missing = BTreeSet::new();
        for file in files {
            let owner =
                self.packages.iter().filter(|p| file.starts_with(&p.dir)).max_by_key(|p| p.dir.components().count());
            if let Some(p) = owner.filter(|p| !(p.uses_tw || p.name == FACADE)) {
                missing.insert((p.name.clone(), p.manifest.clone()));
            }
        }
        missing.into_iter().collect()
    }

    /// The crates checked against the project `config` (canonical) that an
    /// app compiles without being one of the crate's projects: the app's CSS
    /// may lack a class that the crate was allowed to use. An app is a
    /// package with a binary or `cdylib` target. A crate project whose
    /// directory is above the app's project is what every app under it
    /// shares, so that is fine.
    fn compiled_elsewhere(&self, config: &Path) -> Vec<Elsewhere> {
        let mut found: Vec<Elsewhere> = Vec::new();
        for app in self.packages.iter().filter(|p| p.app) {
            // Everything the app compiles, through path dependencies.
            let mut reached: Vec<&Package> = vec![app];
            let mut at = 0;
            while let Some(package) = reached.get(at).copied() {
                at += 1;
                for dep in self.packages.iter().filter(|d| package.deps.contains(&d.dir)) {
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
                    let entry = (app.name.clone(), other.clone());
                    match found.iter_mut().find(|f| f.dir == krate.dir) {
                        Some(f) => f.apps.push(entry),
                        None => found.push(Elsewhere {
                            krate: krate.name.clone(),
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
    let generated = Generator::of(&config).manifest(false, false)?;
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

impl Versions {
    /// How the dependency's version (`theirs`) relates to this tool's (`ours`).
    fn of(ours: &str, theirs: &str) -> Versions {
        // `0.2.1-rc.1` counts as `0.2.1`: a pre-release is not told from its release.
        let numbers = |v: &str| v.split(['.', '-', '+']).map_while(|n| n.parse::<u64>().ok()).collect::<Vec<_>>();
        if ours == theirs {
            Versions::Same
        } else if Versions::release_line(ours) != Versions::release_line(theirs) {
            Versions::Incompatible
        } else if numbers(ours) > numbers(theirs) {
            Versions::ToolNewer
        } else {
            Versions::ToolOlder
        }
    }

    /// A version's release line: `major`, or `0.minor` before 1.0. Within one
    /// line, the newer reads the manifest of the older.
    fn release_line(version: &str) -> (&str, &str) {
        let mut parts = version.split('.');
        let major = parts.next().unwrap_or_default();
        let minor = parts.next().unwrap_or_default();
        (major, if major == "0" { minor } else { "" })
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
        match Versions::of(ours, theirs) {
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
    let mut ok = versions_match(project);
    // `manifest --check`
    ok &= Generator::of(&project.config).manifest(true, false)?;
    ok &= fmt(project, true)?;
    if project.settings.inline.is_some() {
        ok &= inline(project, true)?;
    }
    match verify(project, false) {
        Ok(passed) => ok &= passed,
        // No manifest: the other checks still run.
        Err(e) => {
            eprintln!("error: {e}");
            ok = false;
        }
    }
    if project.settings.lint {
        ok &= lint(project)?;
    }
    if let Some(workspace) = Workspace::of(&project.root) {
        let found = workspace.compiled_elsewhere(&project.config);
        for found in found.iter().filter(|found| project.first_of(&found.projects)) {
            ok = false;
            let list = |paths: &[PathBuf]| paths.iter().map(|p| project.rel(p)).collect::<Vec<_>>().join(" and ");
            // An app's stylesheet says more than its project's config.
            let css = |config: &PathBuf| {
                let input = Config::read(config).ok().and_then(|settings| settings.input);
                project.rel(input.as_ref().unwrap_or(config))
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

#[cfg(test)]
mod tests {
    use super::{
        locked_versions, parse_args, runs, tw_import_at, wrappable, Args, Cli, Command, Span, Versions, Workspace,
    };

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
        let workspace = Workspace::parse(&metadata);
        let found = |config: &str| workspace.compiled_elsewhere(&root.join(config));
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
            Workspace::parse(&metadata).without_dependency(&files),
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
        assert_eq!(Versions::of("0.1.0", "0.1.0"), Versions::Same);
        assert_eq!(Versions::of("0.1.0", "0.1.3"), Versions::ToolOlder);
        assert_eq!(Versions::of("0.1.3", "0.1.0"), Versions::ToolNewer);
        assert_eq!(Versions::of("0.1.10", "0.1.9"), Versions::ToolNewer);
        assert_eq!(Versions::of("0.1.3", "0.1.3-rc.1"), Versions::ToolOlder);
        assert_eq!(Versions::of("0.1.3-rc.1", "0.1.3"), Versions::ToolOlder);
        assert_eq!(Versions::of("0.1.4-rc.1", "0.1.3"), Versions::ToolNewer);
        assert_eq!(Versions::of("0.1.0", "0.2.0"), Versions::Incompatible);
        assert_eq!(Versions::of("1.2.0", "1.4.1"), Versions::ToolOlder);
        assert_eq!(Versions::of("1.2.0", "2.0.0"), Versions::Incompatible);
    }
    use std::path::PathBuf;

    fn parse(line: &str) -> Result<Cli, String> {
        parse_args(&line.split_whitespace().map(str::to_string).collect::<Vec<_>>())
    }

    #[test]
    fn parses_commands_and_their_flags() {
        let run = |command: Command| Args { command, config: None, all: false };
        assert_eq!(parse("tw fmt"), Ok(Cli::Run(run(Command::Fmt { check: false }))));
        assert_eq!(parse("fmt --check"), Ok(Cli::Run(run(Command::Fmt { check: true }))));
        assert_eq!(
            parse("tw --config a/tw.json manifest --report --check"),
            Ok(Cli::Run(Args {
                config: Some(PathBuf::from("a/tw.json")),
                ..run(Command::Manifest { check: true, report: true })
            }))
        );
        assert_eq!(parse("manifest --report"), Ok(Cli::Run(run(Command::Manifest { check: false, report: true }))));
        assert_eq!(
            parse("init --input app.css --config x.json"),
            Ok(Cli::Init { input: Some(PathBuf::from("app.css")), config: Some(PathBuf::from("x.json")) })
        );
        assert_eq!(parse("tw init"), Ok(Cli::Init { input: None, config: None }));
        assert_eq!(parse("lint"), Ok(Cli::Run(run(Command::Lint))));
        assert_eq!(parse("tw check --all"), Ok(Cli::Run(Args { all: true, ..run(Command::Check) })));
        assert_eq!(parse("--all fmt --check"), Ok(Cli::Run(Args { all: true, ..run(Command::Fmt { check: true }) })));
        for (line, command) in [
            ("inline --check", Command::Inline { check: true }),
            ("migrate --check", Command::Migrate { check: true }),
            ("verify --fix", Command::Verify { fix: true }),
            ("dead", Command::Dead),
            ("install", Command::Install),
        ] {
            assert_eq!(parse(line), Ok(Cli::Run(run(command))), "{line}");
        }
    }

    #[test]
    fn rejects_what_a_command_does_not_take() {
        let err = |line: &str| parse(line).unwrap_err();
        assert_eq!(err("tw fmt --chekc"), "unknown flag `--chekc`");
        assert_eq!(err("lint --check"), "`cargo tw lint` doesn't take `--check`");
        assert_eq!(err("fmt --report"), "`cargo tw fmt` doesn't take `--report`");
        assert_eq!(err("fmt --fix"), "`cargo tw fmt` doesn't take `--fix`");
        assert_eq!(err("verify --check"), "`cargo tw verify` doesn't take `--check`");
        assert_eq!(err("init --all"), "`cargo tw init` doesn't take `--all`");
        assert_eq!(err("manifest --input x.css"), "`cargo tw manifest` doesn't take `--input`");
        assert_eq!(err("init --check"), "`cargo tw init` doesn't take `--check`");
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
            Span { start: i, end: i + s.len() }
        };
        let error = |v: &str| v.contains("legacy").then(|| "unknown class".to_string());
        let attr = |spans: &[Span], unwrappable| crate::literals::Attribute { literals: spans.to_vec(), unwrappable };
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
