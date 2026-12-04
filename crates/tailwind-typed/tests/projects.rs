//! The macros in a build of their own: crates outside this repository,
//! compiled by cargo, which find their manifest as a user's crates do. (This
//! repository's tests name theirs in `$TAILWIND_TYPED_MANIFEST`, so the other
//! tests never look for one.)

use std::path::{Path, PathBuf};
use std::process::Command;

const REPO: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/../..");

/// A workspace of crates, each with `src/lib.rs`.
///
/// The workspaces share a target directory, where crates of the same name
/// and place in two workspaces are one crate to cargo: each would find the
/// other's build in place of its own, and take a changed file for one that
/// is compiled already. So a crate whose build a test follows has a name no
/// other test uses.
struct Workspace {
    root: PathBuf,
}

/// What `cargo check` of one crate said.
struct Checked {
    ok: bool,
    stderr: String,
}

impl Checked {
    #[track_caller]
    fn ok(&self) {
        assert!(self.ok, "{}", self.stderr);
    }

    /// Fails, with each of `fragments` in what it prints.
    #[track_caller]
    fn fails_with(&self, fragments: &[&str]) {
        assert!(!self.ok, "it compiles:\n{}", self.stderr);
        for fragment in fragments {
            assert!(self.stderr.contains(fragment), "no `{fragment}` in:\n{}", self.stderr);
        }
    }
}

impl Workspace {
    fn new(name: &str, crates: &[&str]) -> Workspace {
        let root = std::env::temp_dir().join(format!("tailwind-typed-projects-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let ws = Workspace { root: root.canonicalize().unwrap() };
        let members: Vec<String> = crates.iter().map(|c| format!("{c:?}")).collect();
        ws.write("Cargo.toml", &format!("[workspace]\nresolver = \"2\"\nmembers = [{}]\n", members.join(", ")));
        // The versions this repository builds with: nothing to resolve or download.
        std::fs::copy(Path::new(REPO).join("Cargo.lock"), ws.root.join("Cargo.lock")).unwrap();
        let dependency = Path::new(REPO).join("crates/tailwind-typed").canonicalize().unwrap();
        for krate in crates {
            let name = krate.rsplit('/').next().unwrap();
            ws.write(
                &format!("{krate}/Cargo.toml"),
                &format!(
                    "[package]\nname = \"{name}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\
                     [dependencies]\ntailwind-typed = {{ path = '{}' }}\n",
                    dependency.display()
                ),
            );
            ws.write(&format!("{krate}/src/lib.rs"), "");
        }
        ws
    }

    fn write(&self, file: &str, content: &str) {
        let path = self.root.join(file);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, content).unwrap();
    }

    /// The checked-in project (Tailwind 4.1.5 and a legacy stylesheet) in
    /// `dir`: its config, its manifest and the inputs the manifest is of.
    fn project(&self, dir: &str) {
        let fixture = Path::new(REPO).join("crates/tailwind-typed-core/tests/fixture");
        std::fs::create_dir_all(self.root.join(dir)).unwrap();
        for file in ["tailwind-typed.json", "tw-manifest.json", "tailwind.css", "legacy.css"] {
            std::fs::copy(fixture.join(file), self.root.join(dir).join(file)).unwrap();
        }
    }

    /// The manifest in `dir`, with `change` made to it.
    fn change_manifest(&self, dir: &str, change: impl FnOnce(&mut serde_json::Value)) {
        let path = self.root.join(dir).join("tw-manifest.json");
        let mut manifest = serde_json::from_str(&std::fs::read_to_string(&path).unwrap()).unwrap();
        change(&mut manifest);
        std::fs::write(path, manifest.to_string()).unwrap();
    }

    /// `cargo check` of the crate `name`, with `lib` as its `src/lib.rs`.
    fn check(&self, krate: &str, lib: &str) -> Checked {
        self.write(&format!("{krate}/src/lib.rs"), lib);
        self.check_again(krate, &[])
    }

    /// `cargo check` of the crate as it is, with `env` set.
    fn check_again(&self, krate: &str, env: &[(&str, &str)]) -> Checked {
        let out = self.cargo_check(krate, env, "human");
        Checked { ok: out.status.success(), stderr: String::from_utf8_lossy(&out.stderr).replace('\\', "/") }
    }

    /// Whether cargo has nothing to compile for the crate as it is.
    fn is_fresh(&self, krate: &str) -> bool {
        let out = self.cargo_check(krate, &[], "json");
        assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
        let name = krate.rsplit('/').next().unwrap();
        let messages = String::from_utf8(out.stdout).unwrap();
        let mut messages = messages.lines().map(|line| serde_json::from_str::<serde_json::Value>(line).unwrap());
        let artifact = messages.find(|m| m["reason"] == "compiler-artifact" && m["target"]["name"] == name);
        artifact.expect("the crate is checked")["fresh"].as_bool().unwrap()
    }

    /// `cargo check` of the crate, with `env` set and its messages in `format`.
    fn cargo_check(&self, krate: &str, env: &[(&str, &str)], format: &str) -> std::process::Output {
        // One target directory for every workspace here and every run: the
        // dependencies are compiled once. Next to trybuild's.
        let target = Path::new(env!("CARGO_TARGET_TMPDIR")).join("../tests/projects");
        Command::new(std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into()))
            .args(["check", "--offline", "--quiet", "--color", "never", "--message-format", format])
            .args(["-p", krate.rsplit('/').next().unwrap()])
            .current_dir(&self.root)
            .env("CARGO_TARGET_DIR", target)
            // What this repository's own tests are given, and what the shell
            // that runs them may have set.
            .env_remove("TAILWIND_TYPED_MANIFEST")
            .env_remove("TAILWIND_TYPED_SKIP_COLLISIONS")
            .envs(env.iter().copied())
            .output()
            .expect("cargo runs")
    }
}

impl Drop for Workspace {
    fn drop(&mut self) {
        if !std::thread::panicking() {
            let _ = std::fs::remove_dir_all(&self.root);
        }
    }
}

const GOOD: &str = "use tailwind_typed::{tw, Tw};\npub const A: Tw = tw!(\"flex p-4\");\n";

/// The nearest `tailwind-typed.json` above the crate decides, and the
/// project's bans and legacy stylesheet are the ones that apply.
#[test]
fn a_crate_is_checked_against_its_project() {
    let ws = Workspace::new("nearest", &["app", "app/crates/ui", "loose"]);
    ws.project("app");
    ws.check("app", GOOD).ok();
    ws.check("app/crates/ui", GOOD).ok();
    // The fixture's config bans `font-bold`, and its legacy stylesheet has a `.h-1`.
    let bad = "use tailwind_typed::{tw, Tw};\npub const A: Tw = tw!(\"font-bold\");\npub const B: Tw = tw!(\"h-1\");\n\
               pub const C: Tw = tw!(\"flxe\");\n";
    ws.check("app/crates/ui", bad).fails_with(&[
        "`font-bold` is banned in this project (`font-bold`): the design system has no bold",
        "`h-1` collides with a legacy class",
        "unknown utility `flxe`: Tailwind 4.1.5 generates nothing for it",
    ]);

    // No project above the crate: said once, at the crate's first macro.
    let none = ws.check("loose", &format!("{GOOD}pub const B: Tw = tw!(\"p-2\");\n"));
    none.fails_with(&["no tw-manifest.json found in", "or its parents; run `cargo tw init` in your project root"]);
    assert_eq!(none.stderr.matches("no tw-manifest.json found").count(), 1, "{}", none.stderr);
    // A manifest alone is a project too.
    std::fs::copy(ws.root.join("app/tw-manifest.json"), ws.root.join("loose/tw-manifest.json")).unwrap();
    ws.check_again("loose", &[]).ok();

    // `$TAILWIND_TYPED_MANIFEST` names one, as seen from the crate. The crate
    // is compiled again when the variable changes, though nothing else did.
    ws.change_manifest("app", |m| m["collisions"]["flex"] = "legacy `.flex` also sets `gap: 1rem`".into());
    ws.check_again("loose", &[]).ok();
    ws.check_again("loose", &[("TAILWIND_TYPED_MANIFEST", "../app/tw-manifest.json")])
        .fails_with(&["`flex` collides with a legacy class: legacy `.flex` also sets `gap: 1rem`"]);
    ws.check_again("loose", &[]).ok();
    ws.check_again("loose", &[("TAILWIND_TYPED_MANIFEST", "nowhere.json")])
        .fails_with(&["TAILWIND_TYPED_MANIFEST=", "nowhere.json does not exist"]);
}

/// A crate that two apps compile must pass in each, and a problem that only
/// one of them has names it.
#[test]
fn a_link_names_the_projects_of_a_crate() {
    let ws = Workspace::new("link", &["shared", "pages/cart"]);
    ws.project("apps/shop");
    ws.project("apps/admin");
    ws.change_manifest("apps/admin", |m| m["collisions"]["grid"] = "legacy `.grid` also sets `gap: 1rem`".into());
    ws.write("shared/tailwind-typed.json", "{ \"project\": [\"../apps/shop\", \"../apps/admin\"] }\n");
    ws.write("pages/tailwind-typed.json", "{ \"project\": \"../apps/shop\" }\n");

    ws.check("shared", GOOD).ok();
    let grid = "use tailwind_typed::{tw, Tw};\npub const A: Tw = tw!(\"grid\");\npub const B: Tw = tw!(\"flxe\");\n";
    let both = ws.check("shared", grid);
    both.fails_with(&[
        "`grid` collides with a legacy class: legacy `.grid` also sets `gap: 1rem` \
         (in the project of ../apps/admin/tailwind-typed.json)",
        "unknown utility `flxe`",
    ]);
    // What every project says is said as it is.
    assert!(
        !both.stderr.contains("`flxe`: Tailwind 4.1.5 generates nothing for it (in the project"),
        "{}",
        both.stderr
    );
    // The shop alone has no `.grid`.
    ws.check("pages/cart", "use tailwind_typed::{tw, Tw};\npub const A: Tw = tw!(\"grid\");\n").ok();

    // A project without a manifest yet, and a link that can't be read.
    std::fs::remove_file(ws.root.join("apps/admin/tw-manifest.json")).unwrap();
    ws.check("shared", GOOD).fails_with(&[
        "this crate's project, ../apps/admin/tailwind-typed.json (linked by tailwind-typed.json), has no manifest yet; \
         run `cargo tw manifest` in its directory",
    ]);
    ws.write("shared/tailwind-typed.json", "{ \"project\": \"../apps/nowhere\" }\n");
    ws.check_again("shared", &[]).fails_with(&["/tailwind-typed.json: \"project\" names", "which does not exist"]);
}

/// Cargo compiles the crate again when the manifest or one of its sources
/// changes, and a manifest that no longer goes with its sources is an error.
#[test]
fn a_build_follows_the_manifest_and_its_inputs() {
    let ws = Workspace::new("follows", &["shop"]);
    ws.project("shop");
    ws.check("shop", GOOD).ok();

    // The manifest changed: `flex` is now a collision.
    ws.change_manifest("shop", |m| m["collisions"]["flex"] = "legacy `.flex` also sets `gap: 1rem`".into());
    ws.check_again("shop", &[])
        .fails_with(&["`flex` collides with a legacy class: legacy `.flex` also sets `gap: 1rem`"]);
    ws.project("shop");
    ws.check_again("shop", &[]).ok();

    // The stylesheet changed since the manifest was generated: once per crate.
    let css = std::fs::read_to_string(ws.root.join("shop/tailwind.css")).unwrap();
    ws.write("shop/tailwind.css", &format!("{css}\n@theme {{ --color-brand: #123456; }}\n"));
    let stale = ws.check("shop", &format!("{GOOD}pub const B: Tw = tw!(\"p-2\");\n"));
    stale.fails_with(&[
        "tw-manifest.json is stale: tailwind.css changed since it was generated; regenerate it with `cargo tw manifest`",
    ]);
    assert_eq!(stale.stderr.matches("is stale").count(), 1, "{}", stale.stderr);
    ws.write("shop/tailwind.css", &css);
    ws.check_again("shop", &[]).ok();

    // So did the config, in a field the manifest is derived from.
    ws.write("shop/tailwind-typed.json", "{ \"tailwind_version\": \"4.1.5\", \"input\": \"tailwind.css\" }\n");
    ws.check_again("shop", &[]).fails_with(&["tw-manifest.json is stale: tailwind-typed.json changed"]);
}

/// A legacy stylesheet may be what a build script writes, in a crate that
/// this one doesn't depend on: when this one is compiled, the stylesheet is
/// then the one of an earlier build (of another branch, or from a cache). So
/// the macros don't say whether the manifest is the one for it (`cargo tw
/// check` does), and cargo doesn't compile the crate again when it changes.
#[test]
fn a_build_does_not_follow_a_legacy_stylesheet() {
    let ws = Workspace::new("legacy", &["site"]);
    ws.project("site");
    // Not the one the manifest was generated from: Tailwind has `flex` too.
    let css = std::fs::read_to_string(ws.root.join("site/legacy.css")).unwrap();
    let edited = css.replace(".flex { display: flex; }", ".flex { display: inline-flex; }");
    assert_ne!(edited, css);
    ws.write("site/legacy.css", &edited);
    ws.check("site", GOOD).ok();
    assert!(ws.is_fresh("site"));

    ws.write("site/legacy.css", &css);
    assert!(ws.is_fresh("site"), "an edit to the legacy stylesheet compiles nothing");
    // Unlike a source of the manifest, even one written again as it was.
    let source = std::fs::read_to_string(ws.root.join("site/tailwind.css")).unwrap();
    ws.write("site/tailwind.css", &source);
    assert!(!ws.is_fresh("site"));
}

/// The legacy stylesheet may be written by a build that needs a `tw!` crate
/// compiled. A class of that crate which collides with a rule that was just
/// deleted then can't compile, so the stylesheet without the rule is never
/// written and the manifest keeps the collision. `$TAILWIND_TYPED_SKIP_COLLISIONS`
/// is the way out: collisions aren't errors in that one build.
#[test]
fn a_build_can_skip_the_legacy_collisions() {
    const SKIP: &str = "TAILWIND_TYPED_SKIP_COLLISIONS";
    let ws = Workspace::new("collisions", &["kiosk"]);
    ws.project("kiosk");
    let lib = "use tailwind_typed::{tw, tw_fmt, Tw, TwString, TwVariant};\n\
               pub const A: Tw = tw!(\"font-medium\");\n\
               #[derive(TwVariant)]\npub enum Size {\n    #[tw(\"h-1\")]\n    Small,\n}\n\
               pub fn f(a: Tw) -> TwString {\n    tw_fmt!(\"whitespace-pre {a}\")\n}\n";
    let collisions = [
        "`font-medium` collides with a legacy class",
        "`h-1` collides with a legacy class",
        "`whitespace-pre` collides with a legacy class",
    ];
    ws.check("kiosk", lib).fails_with(&collisions);
    ws.check_again("kiosk", &[(SKIP, "0")]).fails_with(&collisions);
    ws.check_again("kiosk", &[(SKIP, "1")]).ok();
    // Cargo follows the variable: the build after it reports them again.
    ws.check_again("kiosk", &[]).fails_with(&collisions);

    // Only the collisions are skipped.
    ws.write("kiosk/src/lib.rs", &lib.replace("h-1", "h-1 flx"));
    let typo = ws.check_again("kiosk", &[(SKIP, "1")]);
    typo.fails_with(&["unknown utility `flx`"]);
    assert!(!typo.stderr.contains("collides"), "{}", typo.stderr);
}
