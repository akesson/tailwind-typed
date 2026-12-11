//! `cargo tw` end to end: the binary, run on projects written to a temporary
//! directory. What a command prints, what it writes and its exit code.
//!
//! The tests under "With Tailwind" run the generator, so they need Node and
//! npm (and, the first time, the network: the generator is installed once into
//! a cache under `target/`, not into the user's).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The Tailwind the embedded lockfile pins: no other version is installed here.
const TAILWIND: &str = "4.1.5";

/// Sources that Tailwind reads from `src/` only, so the manifest and the
/// config next to the stylesheet are not scanned.
const STYLESHEET: &str = "@import \"tailwindcss\" source(none);\n@source \"./src\";\n";

fn config(more: &str) -> String {
    format!("{{ \"tailwind_version\": \"{TAILWIND}\", \"input\": \"tailwind.css\"{more} }}\n")
}

/// What a run printed, with `/` in paths on every platform.
struct Output {
    code: Option<i32>,
    stdout: String,
    stderr: String,
    /// What it printed, as it is.
    raw_stdout: String,
}

impl Output {
    #[track_caller]
    fn code(&self, code: i32) -> &Output {
        assert_eq!(self.code, Some(code), "\n--- stdout\n{}\n--- stderr\n{}", self.stdout, self.stderr);
        self
    }

    /// Exit code 0.
    #[track_caller]
    fn ok(&self) -> &Output {
        self.code(0)
    }

    /// Exit code 1: the command ran and found something, or failed.
    #[track_caller]
    fn fails(&self) -> &Output {
        self.code(1)
    }

    #[track_caller]
    fn stdout(&self, fragment: &str) -> &Output {
        assert!(self.stdout.contains(fragment), "stdout lacks `{fragment}`:\n{}", self.stdout);
        self
    }

    #[track_caller]
    fn stderr(&self, fragment: &str) -> &Output {
        assert!(self.stderr.contains(fragment), "stderr lacks `{fragment}`:\n{}", self.stderr);
        self
    }

    #[track_caller]
    fn silent_about(&self, fragment: &str) -> &Output {
        assert!(!self.stdout.contains(fragment), "stdout has `{fragment}`:\n{}", self.stdout);
        assert!(!self.stderr.contains(fragment), "stderr has `{fragment}`:\n{}", self.stderr);
        self
    }
}

/// A directory tree of its own, removed when the test passes (and kept for a
/// look when it fails).
struct Tree {
    root: PathBuf,
}

impl Tree {
    /// `files` are (path, content).
    fn new(name: &str, files: &[(&str, &str)]) -> Tree {
        // Outside the repository: a project's links are looked for in its Cargo workspace.
        let root = std::env::temp_dir().join(format!("cargo-tw-cli-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let tree = Tree { root: canonical(&root) };
        for (path, content) in files {
            tree.write(path, content);
        }
        tree
    }

    fn path(&self, file: &str) -> PathBuf {
        self.root.join(file)
    }

    fn write(&self, file: &str, content: &str) {
        let path = self.path(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    #[track_caller]
    fn read(&self, file: &str) -> String {
        std::fs::read_to_string(self.path(file)).unwrap_or_else(|e| panic!("{file}: {e}"))
    }

    /// `cargo tw <args>` in the root.
    fn tw(&self, args: &[&str]) -> Output {
        self.tw_in("", args)
    }

    /// `cargo tw <args>` in `dir`.
    fn tw_in(&self, dir: &str, args: &[&str]) -> Output {
        run(cargo_tw().arg("tw").args(args).current_dir(self.path(dir)), None)
    }
}

impl Drop for Tree {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}

/// The path without symlinks, and on Windows without the `\\?\` prefix (which
/// Node doesn't take as a working directory).
fn canonical(path: &Path) -> PathBuf {
    let path = path.canonicalize().unwrap();
    match path.to_str().and_then(|p| p.strip_prefix(r"\\?\")) {
        Some(rest) if !rest.starts_with("UNC") => PathBuf::from(rest),
        _ => path,
    }
}

/// The binary, with the generator's cache under `target/`.
fn cargo_tw() -> Command {
    let cache = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cache");
    let mut command = Command::new(env!("CARGO_BIN_EXE_cargo-tw"));
    command.env("XDG_CACHE_HOME", &cache).env("LOCALAPPDATA", &cache);
    command
}

fn run(command: &mut Command, stdin: Option<&str>) -> Output {
    let mut child = command
        .stdin(if stdin.is_some() { Stdio::piped() } else { Stdio::null() })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("cargo-tw runs");
    if let Some(input) = stdin {
        child.stdin.take().unwrap().write_all(input.as_bytes()).unwrap();
    }
    let out = child.wait_with_output().unwrap();
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).replace('\\', "/").replace("\r\n", "\n");
    Output {
        code: out.status.code(),
        stdout: text(&out.stdout),
        stderr: text(&out.stderr),
        raw_stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
    }
}

// ---------------------------------------------------------------------------
// Without Tailwind

#[test]
fn help_version_and_usage_errors() {
    let dir = Tree::new("usage", &[]);
    dir.tw(&["--help"]).ok().stdout("usage: cargo tw <command>").stdout("migrate [--check]");
    dir.tw(&["-V"]).ok().stdout(&format!("cargo-tw {}", env!("CARGO_PKG_VERSION")));
    // A usage error is 2, with the usage; a command that fails is 1.
    dir.tw(&["frmt"]).code(2).stderr("error: unknown command `frmt`").stderr("usage: cargo tw <command>");
    dir.tw(&["lint", "--check"]).code(2).stderr("`cargo tw lint` doesn't take `--check`");
    dir.tw(&["lint"]).fails().stderr("error: no tailwind-typed.json in").stderr("(pass --config)");
    dir.tw(&["lint", "--config", "nowhere.json"]).fails().stderr("nowhere.json: ");
    // Without the `tw` that `cargo tw` passes.
    run(cargo_tw().arg("--version").current_dir(&dir.root), None).ok().stdout("cargo-tw ");
}

#[test]
fn literals_for_the_generator() {
    let source =
        "// é\nconst A: Tw = tw!(\"p-2 flex\");\nfn f() { tw_fmt!(\"{}\", if a { \"w-4\" } else { \"\" }); }\n";
    let dir = Tree::new(
        "literals",
        &[
            ("a.rs", source),
            ("none.rs", "fn two() {}\n"),
            ("plain.rs", "fn f() {}\n"),
            ("open.rs", "const A: Tw = tw!(\"p-2\");\nconst B: &str = \"open;\n"),
        ],
    );
    std::fs::write(dir.path("latin1.rs"), b"// \xe9\nconst A: Tw = tw!(\"p-2\");\n").unwrap();
    let file = |name: &str| dir.path(name).to_string_lossy().into_owned();
    let literals = |input: &str| run(cargo_tw().args(["tw", "literals"]).current_dir(&dir.root), Some(input));

    let files = ["a.rs", "none.rs", "plain.rs", "open.rs", "latin1.rs", "gone.rs"].map(file);
    let out = literals(&serde_json::to_string(&files).unwrap());
    out.ok();
    // Byte ranges, quotes included: the files with literals only.
    let ranges: serde_json::Value =
        serde_json::from_str(&out.raw_stdout).unwrap_or_else(|e| panic!("{e}: {}", out.raw_stdout));
    let at = |text: &str| {
        let start = source.find(text).unwrap();
        serde_json::json!([start, start + text.len()])
    };
    let expected = serde_json::json!({ file("a.rs"): [at("\"p-2 flex\""), at("\"{}\""), at("\"w-4\""), at("\"\"")] });
    assert_eq!(ranges, expected);
    // What can't be read as Rust is said, and its literals count as plain strings.
    out.stderr("open.rs doesn't lex at line 2, column 17, so its tw! literals are read as plain strings")
        .stderr("latin1.rs is not UTF-8, so its tw! literals are read as plain strings")
        .silent_about("gone.rs");

    literals("not json").fails().stderr("error: unexpected input: ");
    literals("[]").ok().stdout("{}");
}

#[test]
fn lint_lists_the_class_strings_nothing_checks() {
    let dir = Tree::new(
        "lint",
        &[
            ("tailwind-typed.json", &config("")),
            (
                "src/main.rs",
                "fn view() -> Element {\n    rsx! {\n        div { class: \"card p-2\" }\n        \
                 p { class: if on { \"flex\" } else { \"\" } }\n        \
                 span { class: tw_fmt!(\"p-2 {}\", unchecked(&extra)) }\n        \
                 Card { class: \"a prop\" }\n    }\n}\n",
            ),
            ("src/open.rs", "fn f() { let class = \"open; }\n"),
            ("src/other.rs", "fn nothing() {}\n"),
        ],
    );
    dir.tw(&["lint"])
        .fails()
        .stdout("src/main.rs:3: unchecked class string \"card p-2\"")
        .stdout("src/main.rs:4: unchecked class string \"flex\"")
        .stdout("src/main.rs:5: note: unchecked(…)")
        .stderr("2 class string(s) nothing checks; use tw!(\"…\") or tw_fmt!(\"…\")")
        .stderr("warning: skipping")
        .stderr("src/open.rs: doesn't lex at line 1, column 22")
        .silent_about("a prop");

    dir.write(
        "src/main.rs",
        "fn view() -> Element { rsx! { div { class: tw_fmt!(\"p-2 {}\", unchecked(&extra)) } } }\n",
    );
    dir.tw(&["lint"]).ok().stdout("no unchecked class strings (1 deliberate unchecked(…) use(s))");
    // Files are named as seen from where the command is run.
    dir.write("src/main.rs", "fn view() -> Element { rsx! { div { class: \"card\" } } }\n");
    dir.tw_in("src", &["lint"])
        .fails()
        .stdout("main.rs:1: unchecked class string \"card\"")
        .silent_about("src/main.rs");
}

#[test]
fn inline_writes_the_classes_the_macros_check() {
    let source = "const A: Tw = tw!(\"p-2 {BASE}\n    flex\");\n\
                  fn f(full: bool) -> TwString {\n    \
                  tw_fmt!(\"mt-2 {} {if full { \\\"w-full\\\" } else { \\\"\\\" }}\", if full { \"gap-2\" } else { \"gap-4\" })\n}\n\
                  #[derive(TwVariant)]\nenum Size { #[tw(\"size-4\")] Small }\n\
                  const QUOTE: Tw = tw!(r#\"content-['\"']\"#);\n\
                  const BROKEN: Tw = tw!(\"p-4 {\");\n\
                  fn plain() -> &'static str { \"not-checked\" }\n";
    let dir = Tree::new(
        "inline",
        &[("tailwind-typed.json", &config(", \"inline\": \"gen/tw-inline.css\"")), ("src/main.rs", source)],
    );
    dir.tw(&["inline", "--check"]).fails().stderr("gen/tw-inline.css is stale; run `cargo tw inline`");
    assert!(!dir.path("gen/tw-inline.css").exists(), "--check writes nothing");
    // The directory is the project's to make.
    dir.tw(&["inline"]).fails().stderr("gen/tw-inline.css: ");
    std::fs::create_dir(dir.path("gen")).unwrap();

    dir.tw(&["inline"]).ok().stdout("wrote gen/tw-inline.css (8 classes)");
    assert_eq!(
        dir.read("gen/tw-inline.css"),
        "/* Generated by `cargo tw inline` from the tw!/tw_fmt!/#[tw] literals; do not edit. */\n\
         @source inline(\"content-['\\\"'] flex gap-2 gap-4 mt-2 p-2 size-4 w-full\");\n"
    );
    dir.tw(&["inline", "--check"]).ok().stdout("gen/tw-inline.css is up to date (8 classes)");
    dir.tw(&["inline"]).ok().stdout("gen/tw-inline.css is up to date (8 classes)");

    // Tailwind expands braces in `@source inline(…)`. The class is as the
    // source spells it (`{{` too): that is what Tailwind reads there.
    dir.write("src/braces.rs", "const B: Tw = tw!(\"content-['{{x}}']\");\n");
    dir.tw(&["inline"]).fails().stderr("can't hold a class with braces (Tailwind expands them): content-['{{x}}']");
    std::fs::remove_file(dir.path("src/braces.rs")).unwrap();

    dir.write("tailwind-typed.json", &config(""));
    dir.tw(&["inline"]).fails().stderr("error: set \"inline\": \"path/to/tw-inline.css\" in tailwind-typed.json");
}

/// The checked-in manifest (Tailwind 4.1.5 and a legacy stylesheet), with the
/// config and the inputs it was generated from: fresh, without running Node.
fn fixture_project(name: &str, files: &[(&str, &str)]) -> Tree {
    let dir = Tree::new(name, files);
    fixture_into(&dir, "");
    dir
}

/// That project in `sub` of `dir`.
fn fixture_into(dir: &Tree, sub: &str) {
    let fixture = Path::new(env!("CARGO_MANIFEST_DIR")).join("../tailwind-typed-core/tests/fixture");
    std::fs::create_dir_all(dir.path(sub)).unwrap();
    for file in ["tailwind-typed.json", "tw-manifest.json", "tailwind.css", "legacy.css"] {
        std::fs::copy(fixture.join(file), dir.path(sub).join(file)).unwrap_or_else(|e| panic!("{file}: {e}"));
    }
}

#[test]
fn migrate_wraps_the_class_strings_that_pass() {
    let source = "#![allow(unused)]\n\
                  fn view() -> Element {\n    rsx! {\n        \
                  div { class: \"flex p-4\", \"text\" }\n        \
                  div { class: \"card flex\" }\n        \
                  div { class: \"p-2 {extra}\" }\n        \
                  div { class: if on { \"gap-2\" } else { \"gap-4\" } }\n        \
                  div { class: if on { \"mt-2\" } else { \"crad\" } }\n        \
                  div { class: tw!(\"mt-4\") }\n    }\n}\n";
    let dir = fixture_project(
        "migrate",
        &[
            ("Cargo.toml", "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n"),
            ("src/main.rs", source),
            (
                "src/imported.rs",
                "use tailwind_typed::{tw, Tw};\nfn v() -> Element { rsx! { p { class: \"gap-2\" } } }\n",
            ),
        ],
    );
    let listed = |out: &Output| {
        out.stdout("src/main.rs:5: left as is: \"card flex\": unknown utility `card`")
            .stdout("src/main.rs:6: left as is: \"p-2 {extra}\" is formatted; use tw_fmt! with checked parts")
            .stdout("src/main.rs:8: left as is: \"mt-2\": another string of this class attribute can't be wrapped")
            .stdout("src/main.rs:8: left as is: \"crad\": unknown utility `crad`")
            // The crate can't name `tw!` yet.
            .stderr("without depending on `tailwind-typed`; add it")
            .stderr("Cargo.toml (app)");
    };
    let check = dir.tw(&["migrate", "--check"]);
    check
        .fails()
        .stdout("src/main.rs:4: can be wrapped in tw!: \"flex p-4\"")
        .stdout("src/main.rs:7: can be wrapped in tw!: \"gap-2\"")
        .stdout("src/main.rs:7: can be wrapped in tw!: \"gap-4\"")
        .stdout("src/imported.rs:2: can be wrapped in tw!: \"gap-2\"")
        .stderr("4 class string(s) can be wrapped, 4 left as is")
        .stderr("1 crate(s) use, or will use, `tw!`");
    listed(&check);
    assert_eq!(dir.read("src/main.rs"), source, "--check writes nothing");

    let migrated = dir.tw(&["migrate"]);
    migrated
        .ok()
        .stdout("wrapped 3 class string(s) in src/main.rs")
        .stdout("wrapped 1 class string(s) in src/imported.rs")
        .stderr("4 class string(s) wrapped, 4 left as is")
        .stderr("1 crate(s) use `tw!`");
    listed(&migrated);
    // The import goes after the inner attribute; a file that has it gets none.
    assert_eq!(
        dir.read("src/main.rs"),
        "#![allow(unused)]\nuse tailwind_typed::tw;\n\
         fn view() -> Element {\n    rsx! {\n        \
         div { class: tw!(\"flex p-4\"), \"text\" }\n        \
         div { class: \"card flex\" }\n        \
         div { class: \"p-2 {extra}\" }\n        \
         div { class: if on { tw!(\"gap-2\") } else { tw!(\"gap-4\") } }\n        \
         div { class: if on { \"mt-2\" } else { \"crad\" } }\n        \
         div { class: tw!(\"mt-4\") }\n    }\n}\n"
    );
    assert_eq!(
        dir.read("src/imported.rs"),
        "use tailwind_typed::{tw, Tw};\nfn v() -> Element { rsx! { p { class: tw!(\"gap-2\") } } }\n"
    );
    // Nothing left to wrap: `--check` passes, though strings are left as they are.
    dir.tw(&["migrate", "--check"]).ok().stderr("0 class string(s) can be wrapped, 4 left as is");

    // With the dependency, nothing to say about it.
    dir.write(
        "Cargo.toml",
        "[package]\nname = \"app\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\ntailwind-typed = \"0.2\"\n",
    );
    dir.tw(&["migrate", "--check"]).ok().silent_about("without depending");
}

#[test]
fn a_manifest_that_is_missing_or_stale_stops_migrate() {
    let dir =
        fixture_project("migrate-stale", &[("src/main.rs", "fn v() -> Element { rsx! { p { class: \"flex\" } } }\n")]);
    dir.write("tailwind.css", &(dir.read("tailwind.css") + "\n@theme { --color-brand: #123456; }\n"));
    dir.tw(&["migrate"])
        .fails()
        .stderr("tw-manifest.json is stale: tailwind.css changed since it was generated; regenerate it with `cargo tw manifest`");
    std::fs::remove_file(dir.path("tw-manifest.json")).unwrap();
    dir.tw(&["migrate"])
        .fails()
        .stderr("error: tailwind-typed.json has no manifest yet; run `cargo tw manifest` first");
    assert!(dir.read("src/main.rs").contains("class: \"flex\""), "nothing is wrapped");
}

/// A crate that two apps compile is checked against each: a string is wrapped
/// when it passes in both.
#[test]
fn migrate_checks_a_shared_crate_against_each_of_its_projects() {
    let dir = Tree::new(
        "migrate-shared",
        &[
            ("Cargo.toml", "[workspace]\nmembers = []\n"),
            ("shared/tailwind-typed.json", "{ \"project\": [\"../apps/shop\", \"../apps/admin\"] }\n"),
            (
                "shared/src/lib.rs",
                "use tailwind_typed::tw;\nfn v() -> Element {\n    rsx! {\n        \
                 p { class: \"grid\" }\n        p { class: \"gap-2\" }\n    }\n}\n",
            ),
            (
                "apps/shop/src/main.rs",
                "use tailwind_typed::tw;\nfn v() -> Element { rsx! { p { class: \"grid\" } } }\n",
            ),
        ],
    );
    fixture_into(&dir, "apps/shop");
    fixture_into(&dir, "apps/admin");
    // The admin app has a legacy `.grid`.
    let mut manifest: serde_json::Value = serde_json::from_str(&dir.read("apps/admin/tw-manifest.json")).unwrap();
    manifest["collisions"]["grid"] = "legacy `.grid` also sets `gap: 1rem`".into();
    dir.write("apps/admin/tw-manifest.json", &manifest.to_string());

    dir.tw_in("apps/shop", &["migrate"])
        .ok()
        .stdout("../../shared/src/lib.rs:4: left as is: \"grid\": `grid` collides with a legacy class")
        .stdout("(in the project of ../admin/tailwind-typed.json)")
        .stdout("wrapped 1 class string(s) in ../../shared/src/lib.rs")
        .stdout("wrapped 1 class string(s) in src/main.rs");
    assert!(dir.read("shared/src/lib.rs").contains("p { class: \"grid\" }\n        p { class: tw!(\"gap-2\") }"));
    // The shop's own code is checked against the shop only.
    assert!(dir.read("apps/shop/src/main.rs").contains("class: tw!(\"grid\")"));

    // A project of the crate without a manifest: nothing can be said of the crate.
    std::fs::remove_file(dir.path("apps/admin/tw-manifest.json")).unwrap();
    dir.tw_in("apps/shop", &["migrate"]).fails().stderr("../admin/tailwind-typed.json has no manifest yet");
}

/// A workspace of two apps, a crate of the shop's (`pages`, by a link) and a
/// crate of both (`shared`).
fn workspace(name: &str) -> Tree {
    let page = |class: &str| format!("fn v() -> Element {{ rsx! {{ p {{ class: \"{class}\" }} }} }}\n");
    Tree::new(
        name,
        &[
            ("Cargo.toml", "[workspace]\nmembers = []\n"),
            ("apps/shop/tailwind-typed.json", &config(", \"inline\": \"tw-inline.css\"")),
            ("apps/shop/src/main.rs", "const A: Tw = tw!(\"flex\");\n"),
            ("apps/admin/tailwind-typed.json", &config("")),
            ("apps/admin/src/main.rs", &page("admin-only")),
            ("pages/tailwind-typed.json", "{ \"project\": \"../apps/shop\" }\n"),
            ("pages/cart/src/lib.rs", &(page("cart-only") + "const B: Tw = tw!(\"p-2\");\n")),
            ("shared/tailwind-typed.json", "{ \"project\": [\"../apps/shop\", \"../apps/admin\"] }\n"),
            ("shared/src/lib.rs", &(page("shared-one") + "const C: Tw = tw!(\"gap-2\");\n")),
        ],
    )
}

#[test]
fn a_command_runs_for_every_project_of_the_workspace() {
    let dir = workspace("all");
    // Each project under its name; a crate of several is reported under the
    // first that its link names.
    let all = dir.tw(&["lint", "--all"]);
    all.fails()
        .stdout("apps/admin/tailwind-typed.json:\n")
        .stdout("apps/shop/tailwind-typed.json:\n")
        .stdout("apps/admin/src/main.rs:1: unchecked class string \"admin-only\"")
        .stdout("pages/cart/src/lib.rs:1: unchecked class string \"cart-only\"")
        // `shared` names the shop first.
        .stdout("shared is covered under apps/shop/tailwind-typed.json");
    assert_eq!(all.stdout.matches("shared/src/lib.rs:1: unchecked class string").count(), 1, "{}", all.stdout);

    // `--config` says which workspace: files are still named from where the command is run.
    dir.tw_in("apps", &["lint", "--all", "--config", "shop/tailwind-typed.json"])
        .fails()
        .stdout("admin/tailwind-typed.json:\n")
        .stdout("../pages/cart/src/lib.rs:1: unchecked class string \"cart-only\"");

    // One project: its directory and what links to it.
    dir.tw_in("apps/shop", &["lint"])
        .fails()
        .stdout("../../pages/cart/src/lib.rs:1: unchecked class string \"cart-only\"")
        .stdout("../../shared/src/lib.rs:1: unchecked class string \"shared-one\"")
        .silent_about("admin-only");
    // A link stands for its projects: here both, so each is named.
    dir.tw_in("shared", &["lint"])
        .fails()
        .stdout("../apps/shop/tailwind-typed.json:\n")
        .stdout("../apps/admin/tailwind-typed.json:\n")
        .stdout("src/lib.rs:1: unchecked class string \"shared-one\"");
    dir.tw_in("pages/cart", &["lint"]).fails().stdout("src/lib.rs:1: unchecked class string \"cart-only\"");

    // Not every project writes an inline file; the shop's has its crates' classes.
    dir.tw(&["inline", "--all"])
        .ok()
        .stdout("no \"inline\" in this config: nothing to write")
        .stdout("wrote apps/shop/tw-inline.css (3 classes)");
    assert!(dir.read("apps/shop/tw-inline.css").contains("@source inline(\"flex gap-2 p-2\");"));
    dir.tw(&["inline", "--all", "--check"]).ok().stdout("apps/shop/tw-inline.css is up to date (3 classes)");
    // Asked of that project alone, it is an error.
    dir.tw_in("apps/admin", &["inline"]).fails().stderr("error: set \"inline\"");

    // A link that can't be read is reported, and the projects still run.
    dir.write("broken/tailwind-typed.json", "{ \"project\": \"../apps/nowhere\" }\n");
    dir.tw(&["lint", "--all"])
        .fails()
        .stderr("error: ")
        .stderr("\"project\" names")
        .stderr("which does not exist")
        .stdout("apps/admin/src/main.rs:1: unchecked class string \"admin-only\"");
    dir.tw_in("apps/shop", &["lint"]).fails().stderr("warning: ").stderr("which does not exist");
    dir.tw_in("broken", &["lint"]).fails().stderr("error: ").stderr("which does not exist");
}

#[test]
fn all_needs_a_project() {
    let dir = Tree::new("all-none", &[("Cargo.toml", "[workspace]\nmembers = []\n"), ("src/lib.rs", "")]);
    dir.tw(&["lint", "--all"]).fails().stderr("error: no tailwind-typed.json under ");
    dir.tw(&["init", "--all"]).code(2).stderr("`cargo tw init` doesn't take `--all`");
}

// ---------------------------------------------------------------------------
// With Tailwind (Node and npm)

#[test]
fn init_writes_the_config_and_the_manifest() {
    let dir = Tree::new("init-none", &[("plain.css", ".card { color: red }\n"), ("src/main.rs", "fn main() {}\n")]);
    dir.tw(&["init"]).fails().stderr("no stylesheet with `@import \"tailwindcss\"` found; pass --input <css>");
    assert!(!dir.path("tailwind-typed.json").exists());

    // The stylesheet is found under the directory, and the pinned Tailwind is the default.
    let dir = Tree::new("init", &[("styles/tailwind.css", STYLESHEET), ("styles/src/main.rs", "fn main() {}\n")]);
    let out = dir.tw(&["init"]);
    out.ok()
        .stdout("tailwind-typed.json")
        .stdout(&format!("set \"tailwind_version\" to the Tailwind your build uses (now {TAILWIND})"))
        .stdout("in CI: `cargo tw check`")
        .silent_about("fix the error above");
    let written: serde_json::Value = serde_json::from_str(&dir.read("tailwind-typed.json")).unwrap();
    assert_eq!(written["tailwind_version"], TAILWIND);
    assert_eq!(written["input"], "styles/tailwind.css");
    assert!(dir.path("tw-manifest.json").is_file(), "the manifest is generated");
    dir.tw(&["manifest", "--check"]).ok();
    dir.tw(&["init"]).fails().stderr("tailwind-typed.json already exists");

    // Several stylesheets: the first, and the others are named. The Tailwind
    // that npm installed for the project is the one its build uses.
    let dir = Tree::new(
        "init-several",
        &[
            ("a.css", "@import 'tailwindcss' source(none);\n@source \"./src\";\n"),
            ("b/b.css", STYLESHEET),
            ("plain.css", ".card { color: red }\n"),
            ("node_modules/tailwindcss/package.json", &format!("{{ \"version\": \"{TAILWIND}\" }}")),
            ("src/main.rs", "fn main() {}\n"),
        ],
    );
    dir.tw(&["init"])
        .ok()
        .stderr("using a.css; also found b/b.css (pass --input to choose)")
        .stdout(&format!("\"tailwind_version\" is {TAILWIND}, from node_modules"));
    // `--input` and `--config` choose; the input is written as seen from the config.
    dir.tw(&["init", "--config", "b/tailwind-typed.json", "--input", "b/b.css"]).ok();
    let written: serde_json::Value = serde_json::from_str(&dir.read("b/tailwind-typed.json")).unwrap();
    assert_eq!(written["input"], "b.css");

    // A build that would read the manifest is refused: the config is written,
    // and what to do next starts with the fix.
    let dir =
        Tree::new("init-refused", &[("tailwind.css", "@import \"tailwindcss\";\n"), ("src/main.rs", "fn main() {}\n")]);
    dir.tw(&["init"])
        .fails()
        .stderr("@source not \"./tw-manifest.json\";")
        .stdout("fix the error above, then run `cargo tw manifest`");
    assert!(dir.path("tailwind-typed.json").is_file() && !dir.path("tw-manifest.json").exists());
}

/// A project with unsorted literals, class strings nothing checks and a
/// legacy stylesheet.
fn app(name: &str, more_config: &str) -> Tree {
    Tree::new(
        name,
        &[
            ("tailwind.css", STYLESHEET),
            ("tailwind-typed.json", &config(&format!(", \"legacy\": [\"legacy.css\"]{more_config}"))),
            (
                "legacy.css",
                ".card { border: 1px solid; }\n.unused-thing { color: red; }\n.badge.left-6 { color: red; }\n",
            ),
            (
                "src/main.rs",
                "use tailwind_typed::{tw, tw_fmt, Tw};\n\
                 const A: Tw = tw!(\"p-2 flex\");\n\
                 const B: Tw = tw!(\n    \"gap-2\n     grid\"\n);\n\
                 const ESCAPED: Tw = tw!(\"p-2\\tflex\");\n\
                 fn f(full: bool) -> String {\n    \
                 tw_fmt!(\"p-4 flex {} gap-4 grid-cols-2\", if full { \"w-full\" } else { \"w-4\" }).into()\n}\n\
                 fn view() -> Element {\n    rsx! {\n        \
                 div { class: \"card left-6\", \"text\" }\n        \
                 div { class: \"left-6\" }\n    }\n}\n",
            ),
        ],
    )
}

#[test]
fn fmt_sorts_literals_into_tailwinds_order() {
    let dir = app("fmt", "");
    let before = dir.read("src/main.rs");
    dir.tw(&["fmt", "--check"])
        .fails()
        .stderr("src/main.rs:2: not in Tailwind order; expected \"flex p-2\"")
        .stderr("src/main.rs:4: not in Tailwind order; expected \"grid\n     gap-2\"")
        .stderr("src/main.rs:9: not in Tailwind order; expected \"flex p-4 {} grid-cols-2 gap-4\"")
        .stderr("left 1 literal(s) with escape sequences as written")
        .stderr("3 literal(s) not sorted; run `cargo tw fmt`");
    assert_eq!(dir.read("src/main.rs"), before, "--check writes nothing");

    dir.tw(&["fmt"]).ok().stdout("sorted 3 literal(s) in src/main.rs");
    // Line breaks stay, classes don't cross a placeholder, the rest of the file is as it was.
    assert_eq!(
        dir.read("src/main.rs"),
        before
            .replace("\"p-2 flex\"", "\"flex p-2\"")
            .replace("\"gap-2\n     grid\"", "\"grid\n     gap-2\"")
            .replace("\"p-4 flex {} gap-4 grid-cols-2\"", "\"flex p-4 {} grid-cols-2 gap-4\"")
    );
    dir.tw(&["fmt", "--check"]).ok().stdout("all class literals are in Tailwind order");
    dir.tw(&["fmt"]).ok().stdout("all class literals are in Tailwind order");

    // Nothing to sort needs no generator.
    let none = Tree::new("fmt-none", &[("tailwind-typed.json", "{}"), ("src/main.rs", "fn main() {}\n")]);
    none.tw(&["fmt", "--check"]).ok().stdout("all class literals are in Tailwind order");
}

#[test]
fn manifest_dead_and_install() {
    let dir = app("manifest", "");
    dir.tw(&["manifest", "--check"]).fails();
    // `dead` reads the stylesheets, not the manifest: it needs none.
    assert_eq!(dir.tw(&["dead"]).ok().stdout, "badge\nunused-thing\n");
    dir.tw(&["manifest"]).ok().stdout("1 existing emission hazards");
    dir.tw(&["manifest", "--check"]).ok();
    dir.tw(&["manifest", "--report"]).ok().stdout("left-6: Tailwind's `.left-6` rule also styles legacy elements");
    dir.tw(&["install"]).ok().stdout("the generator is installed in ").stdout("tailwind-typed/generator-");

    // Legacy classes that no source spells out: `card` and `left-6` are in class strings.
    let dead = dir.tw(&["dead"]);
    dead.ok().stderr("2 of 4 legacy classes are not spelled out in any source file");
    assert_eq!(dead.stdout, "badge\nunused-thing\n");
    // A spelling in a tw! literal is a Tailwind class, not a use of the legacy one.
    dir.write("src/more.rs", "const C: Tw = tw!(\"unused-thing\");\nconst NAME: &str = \"badge\";\n");
    assert_eq!(dir.tw(&["dead"]).ok().stdout, "unused-thing\n");

    // A legacy class that tw! literals may use is used by one that names it.
    dir.write("tailwind-typed.json", &config(", \"legacy\": [\"legacy.css\"], \"allow_legacy_classes\": true"));
    dir.tw(&["manifest"]).ok();
    assert_eq!(dir.tw(&["dead"]).ok().stderr("0 of 4 legacy classes").stdout, "");

    // An input that changed since: the manifest no longer answers for the project.
    dir.write("legacy.css", ".card { border: 2px solid; }\n");
    dir.tw(&["manifest", "--check"]).fails();
    dir.tw(&["dead"])
        .fails()
        .stderr("tw-manifest.json is stale: legacy.css changed")
        .stderr("regenerate it with `cargo tw manifest`");

    // A version that can't be installed is refused before npm sees it.
    dir.write("tailwind-typed.json", "{ \"tailwind_version\": \"4.1.5 || evil\", \"input\": \"tailwind.css\" }\n");
    dir.tw(&["install"]).fails().stderr("error: tailwind_version `4.1.5 || evil` is not a version number");
}

/// `tw_px!` gives a number for a custom property's value: the manifest names
/// the properties that have another value somewhere, which a browser takes on
/// some elements, in some media, or everywhere.
#[test]
fn the_manifest_names_the_properties_with_another_value_somewhere() {
    let theme = "@theme {\n  --spacing-plain: 1rem;\n  --spacing-media: 1rem;\n  --spacing-dark: 1rem;\n  \
                 --spacing-layer: 1rem;\n  --spacing-legacy: 1rem;\n  --spacing-same: 1rem;\n}\n\
                 @media (min-width: 768px) { :root { --spacing-media: 2rem; } }\n\
                 .dark { --spacing-dark: 2rem; }\n\
                 @layer base { :root { --spacing-layer: 3rem; } }\n";
    let legacy = ":root { --plain: 1rem; --media: 1rem; --selector: 1rem; --twice: 1rem; --supports: 1rem; \
                  --same: 1rem; --spacing-legacy: 5rem; --spacing-same: 1rem; }\n\
                  @media (min-width: 768px) { :root { --media: 2rem; --only-media: 2rem; } }\n\
                  .dark { --selector: 2rem; --same:  1rem; }\n\
                  .before { --late: 2rem; }\n\
                  :root { --twice: 2rem; --late: 1rem; }\n\
                  @supports (display: grid) { :root { --supports: 2rem; } }\n\
                  @keyframes spin { from { --plain: 9rem; } }\n";
    let dir = Tree::new(
        "overridden",
        &[
            ("tailwind.css", &format!("{STYLESHEET}{theme}")),
            ("tailwind-typed.json", &config(", \"legacy\": [\"legacy.css\"]")),
            ("legacy.css", legacy),
            ("src/main.rs", "fn main() {}\n"),
        ],
    );
    dir.tw(&["manifest"]).ok();
    let manifest: serde_json::Value = serde_json::from_str(&dir.read("tw-manifest.json")).unwrap();
    let overridden: Vec<&str> =
        manifest["vars_overridden"].as_array().unwrap().iter().map(|v| v.as_str().unwrap()).collect();
    assert_eq!(
        overridden,
        [
            "--late",
            "--media",
            "--selector",
            "--spacing-dark",
            "--spacing-layer",
            "--spacing-legacy",
            "--spacing-media",
            "--supports",
            "--twice"
        ]
    );
    // The value is the first one's, as it was; one set on some elements only has none.
    for (name, value) in [("--plain", "1rem"), ("--same", "1rem"), ("--twice", "1rem"), ("--spacing-legacy", "1rem")] {
        assert_eq!(manifest["vars"][name], value, "{name}");
    }
    assert!(manifest["vars"]["--only-media"].is_null());
    // Tailwind's own theme has none: what it writes out is the theme's value.
    assert!(overridden.iter().all(|name| !name.starts_with("--color-") && !name.starts_with("--default-")));
}

/// The generator is installed once per Tailwind version, where the user's
/// cache is: here a cache of the test's own, so that it is installed.
#[test]
fn install_puts_the_generator_into_the_user_cache() {
    let dir = Tree::new("install", &[("tailwind-typed.json", &config(""))]);
    let cache = dir.path("cache");
    let install = || {
        let mut command = cargo_tw();
        command
            .args(["tw", "install"])
            .current_dir(&dir.root)
            .env("XDG_CACHE_HOME", &cache)
            .env("LOCALAPPDATA", &cache);
        run(&mut command, None)
    };
    let first = install();
    first
        .ok()
        .stderr(&format!("installing the tailwind-typed generator for Tailwind {TAILWIND} into"))
        .stdout("the generator is installed in ")
        .stdout("cache/tailwind-typed/generator-");
    let installed: Vec<PathBuf> =
        std::fs::read_dir(cache.join("tailwind-typed")).unwrap().map(|entry| entry.unwrap().path()).collect();
    // One directory, complete: nothing is left of the install that was renamed into place.
    assert_eq!(installed.len(), 1, "{installed:?}");
    for file in ["tw-manifest.mjs", "legacy-facts.mjs", "package.json", "node_modules/tailwindcss/package.json"] {
        assert!(installed[0].join(file).is_file(), "{file}");
    }
    let tailwind = std::fs::read_to_string(installed[0].join("node_modules/tailwindcss/package.json")).unwrap();
    assert!(tailwind.contains(&format!("\"version\": \"{TAILWIND}\"")), "the pinned Tailwind");
    // Installed: nothing to do, and nothing said of installing.
    let again = install();
    again.ok().stdout("the generator is installed in ").silent_about("installing the tailwind-typed generator");
    // What npm says while installing is not the command's output.
    assert_eq!(first.stdout.lines().count(), 1, "{}", first.stdout);
    assert_eq!(again.stdout, first.stdout);
}

#[test]
fn migrate_leaves_the_last_plain_spelling_of_a_hazard() {
    let dir = Tree::new(
        "migrate-hazard",
        &[
            ("tailwind.css", STYLESHEET),
            ("tailwind-typed.json", &config(", \"legacy\": [\"legacy.css\"]")),
            ("legacy.css", ".badge.left-6 { color: red; }\n"),
            ("src/main.rs", "fn v() -> Element {\n    rsx! {\n        p { class: \"left-6\" }\n        p { class: \"flex\" }\n    }\n}\n"),
        ],
    );
    dir.tw(&["manifest"]).ok();
    // `left-6` is emitted because a plain string spells it, and its rule also
    // styles `.badge.left-6`. Wrapped, the class would be a collision.
    dir.tw(&["migrate", "--check"])
        .fails()
        .stdout("src/main.rs:3: left as is: \"left-6\": once the plain strings are wrapped, `left-6` collides with a legacy class")
        .stdout("list the class in \"allow_collisions\" and migrate again")
        .stdout("src/main.rs:4: can be wrapped in tw!: \"flex\"")
        .stderr("1 class string(s) can be wrapped, 1 left as is");
    // With another plain spelling that stays, the string can be wrapped.
    dir.write("src/other.rs", "fn o() -> Element { rsx! { p { class: \"left-6 {x}\" } } }\n");
    dir.tw(&["manifest"]).ok();
    dir.tw(&["migrate"])
        .ok()
        .stdout("wrapped 2 class string(s) in src/main.rs")
        .stderr("2 class string(s) wrapped, 1 left as is");
    assert!(dir.read("src/main.rs").contains("p { class: tw!(\"left-6\") }"));
}

#[test]
fn check_runs_every_check() {
    let dir = app("check", ", \"inline\": \"tw-inline.css\", \"lint\": true");
    // The crate that reads the manifest is the one whose version counts.
    let lock = |version: &str| {
        format!("version = 4\n\n[[package]]\nname = \"tailwind-typed-core\"\nversion = \"{version}\"\n")
    };
    dir.write("Cargo.lock", &lock("0.1.9"));
    // Everything at once: no manifest, unsorted literals, no inline file,
    // unchecked strings, and a `tailwind-typed` of another release line.
    dir.tw(&["check"])
        .fails()
        .stderr("error: Cargo.lock has tailwind-typed-core 0.1.9, but this is cargo-tw")
        .stderr("3 literal(s) not sorted; run `cargo tw fmt`")
        .stderr("tw-inline.css is stale; run `cargo tw inline`")
        .stderr("2 class string(s) nothing checks");

    let ours = env!("CARGO_PKG_VERSION");
    let patch = format!("{}.999", ours.rsplit_once('.').unwrap().0);
    dir.write("Cargo.lock", &lock(&patch));
    dir.tw(&["manifest"]).ok();
    dir.tw(&["fmt"]).ok();
    dir.tw(&["inline"]).ok();
    dir.write(
        "src/main.rs",
        &dir.read("src/main.rs").replace("\"card left-6\"", "tw!(\"flex\")").replace("\"left-6\"", "tw!(\"grid\")"),
    );
    dir.tw(&["manifest"]).ok();
    dir.tw(&["inline"]).ok();
    // A later patch of the same release line reads this tool's manifest: a warning.
    dir.tw(&["check"])
        .ok()
        .stderr(&format!(
            "warning: Cargo.lock has tailwind-typed-core {patch}, this is cargo-tw {ours}; install the same version"
        ))
        .stdout("all class literals are in Tailwind order")
        .stdout("tw-inline.css is up to date")
        .stdout("all class literals pass the check")
        .stdout("no unchecked class strings");
    dir.write("Cargo.lock", &lock(ours));
    dir.tw(&["check"]).ok().silent_about("Cargo.lock");

    // Each check fails `check` on its own.
    dir.write("src/more.rs", "const MORE: Tw = tw!(\"p-8\");\n");
    dir.tw(&["check"]).fails().stderr("tw-inline.css is stale").stdout("all class literals are in Tailwind order");
    dir.write("src/more.rs", "const MORE: Tw = tw!(\"flex block\");\n");
    dir.tw(&["inline"]).ok();
    dir.tw(&["check"])
        .fails()
        .stderr("src/more.rs:1:28: error: `block` conflicts with `flex`")
        .stderr("1 error(s) in class literals");
}

#[test]
fn check_finds_a_crate_that_another_app_compiles() {
    let package = |name: &str, deps: &str| {
        format!("[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n[dependencies]\ntailwind-typed = \"0.2\"\n{deps}")
    };
    let dir = Tree::new(
        "elsewhere",
        &[
            (
                "Cargo.toml",
                "[workspace]\nresolver = \"2\"\nmembers = [\"apps/shop\", \"apps/admin\", \"pages/summary\"]\n",
            ),
            ("apps/shop/Cargo.toml", &package("shop", "summary = { path = \"../../pages/summary\" }\n")),
            ("apps/shop/src/main.rs", "fn main() {}\n"),
            ("apps/shop/tailwind.css", STYLESHEET),
            ("apps/shop/tailwind-typed.json", &config("")),
            ("apps/admin/Cargo.toml", &package("admin", "summary = { path = \"../../pages/summary\" }\n")),
            ("apps/admin/src/main.rs", "fn main() {}\n"),
            ("apps/admin/tailwind.css", STYLESHEET),
            ("apps/admin/tailwind-typed.json", &config("")),
            // Checked against the shop only, though admin compiles it too.
            ("pages/tailwind-typed.json", "{ \"project\": \"../apps/shop\" }\n"),
            ("pages/summary/Cargo.toml", &package("summary", "")),
            ("pages/summary/src/lib.rs", "const A: Tw = tw!(\"flex\");\n"),
        ],
    );
    dir.tw_in("apps/shop", &["manifest"]).ok();
    dir.tw_in("apps/admin", &["manifest"]).ok();
    dir.tw(&["check", "--all"])
        .fails()
        .stderr("error: `summary` is checked against apps/shop/tailwind-typed.json only, but `admin` (CSS from apps/admin/tailwind.css) compiles it too")
        .stderr("put {\"project\":[\"../../apps/shop\",\"../../apps/admin\"]} in pages/summary/tailwind-typed.json");
    // The fix it names.
    dir.write("pages/summary/tailwind-typed.json", "{ \"project\": [\"../../apps/shop\", \"../../apps/admin\"] }\n");
    dir.tw(&["check", "--all"]).ok().silent_about("compiles it too");
}

#[test]
fn verify_lists_every_error_and_fix_writes_the_named_class() {
    let source = "fn view() -> Element {\n    rsx! {\n        \
                  div { class: tw!(\"flex h-[1rem] md:tracking-[0.0125rem]\") }\n        \
                  div { class: tw!(\"crad text-[0.8888rem]/6\") }\n        \
                  div { class: tw_fmt!(\"p-2 {}\", if on { \"tracking-[0.013rem]\" } else { \"\" }) }\n        \
                  div { class: tw_fmt!(\"m-1 {if on { \\\"h-[1rem]\\\" } else { \\\"\\\" }}\") }\n        \
                  div { class: tw!(\"max-w-[18rem]\") }\n        \
                  div { class: tw!(\"\\th-[2rem]\") }\n    }\n}\n";
    // Windows line endings, in a literal too.
    let crlf = "const A: Tw = tw!(\"flex\r\n    h-[1rem]\");\r\n";
    let dir = fixture_project("verify", &[("src/main.rs", source), ("src/crlf.rs", crlf)]);
    let out = dir.tw(&["verify"]);
    out.fails()
        // Every error, where the class is.
        .stderr("src/main.rs:3:32: error: `h-[1rem]` is `h-4`; write that (`cargo tw verify --fix` writes it)\n")
        .stderr("src/main.rs:3:44: error: `tracking-[0.0125rem]` is `tracking-1`; write that (")
        .stderr("src/main.rs:4:27: error: unknown utility `crad`")
        .stderr("src/main.rs:4:32: error: `text-[0.8888rem]/6` is `text-5/6`; write that (")
        .stderr(
            "src/main.rs:5:49: error: `tracking-[0.013rem]` differs from `tracking-1` (`0.0125rem`) only by rounding",
        )
        // Two to choose from: not written.
        .stderr("src/main.rs:7:27: error: `max-w-[18rem]` is `max-w-72` or `max-w-2xs`; write that\n")
        // A string inside the format string, an escape sequence: at the literal, and not written.
        .stderr("src/main.rs:6:30: error: `h-[1rem]` is `h-4`; write that (in `h-[1rem]`)\n")
        .stderr("src/main.rs:8:26: error: `h-[2rem]` is `h-8`; write that (in `h-[2rem]`)\n")
        .stderr("src/crlf.rs:2:5: error: `h-[1rem]` is `h-4`")
        .stderr("9 error(s) in class literals");

    dir.tw(&["verify", "--fix"]).fails().stdout("wrote 4 class(es) in src/main.rs");
    let fixed = dir.read("src/main.rs");
    assert!(fixed.contains("tw!(\"flex h-4 md:tracking-1\")"), "{fixed}");
    assert!(fixed.contains("tw!(\"crad text-5/6\")"), "{fixed}");
    assert!(fixed.contains("if on { \"tracking-1\" }"), "{fixed}");
    // Not where the text isn't the class list as written.
    assert!(fixed.contains("\\\"h-[1rem]\\\""), "{fixed}");
    assert!(fixed.contains("\\th-[2rem]"), "{fixed}");
    assert_eq!(dir.read("src/crlf.rs"), "const A: Tw = tw!(\"flex\r\n    h-4\");\r\n");
    dir.tw(&["verify", "--fix"]).fails().silent_about("wrote").stderr("4 error(s) in class literals");
}
