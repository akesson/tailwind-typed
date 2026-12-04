//! Runs the Node generator, which is embedded in this binary. Tailwind's
//! design system only exists as JavaScript, so the facts must come from Node.

use std::collections::{BTreeMap, HashMap};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::at;
use crate::config::Config;
use crate::literals::Span;

const SCRIPT: &str = include_str!("../generator/tw-manifest.mjs");
const LEGACY_FACTS: &str = include_str!("../generator/legacy-facts.mjs");
const PACKAGE: &str = include_str!("../generator/package.json");
const LOCK: &str = include_str!("../generator/package-lock.json");

/// The Tailwind version the embedded lockfile pins (`generator/package.json` in this crate).
pub fn pinned_version() -> &'static str {
    static PINNED: std::sync::OnceLock<String> = std::sync::OnceLock::new();
    PINNED.get_or_init(|| {
        let v: serde_json::Value = serde_json::from_str(PACKAGE).expect("embedded package.json");
        v["dependencies"]["tailwindcss"].as_str().expect("tailwindcss dependency").to_string()
    })
}

/// The files to install: with the lockfile, for the pinned version; for
/// `other`, another version, with a `package.json` that has `tailwindcss` and
/// `@tailwindcss/oxide` set to it, for npm to resolve.
fn files(other: Option<&str>) -> Result<Vec<(&'static str, String)>, String> {
    let mut files = vec![("tw-manifest.mjs", SCRIPT.to_string()), ("legacy-facts.mjs", LEGACY_FACTS.to_string())];
    match other {
        Some(v) => {
            // An empty version would be npm's "any": the newest Tailwind, unpinned.
            if v.is_empty() || !v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+')) {
                return Err(format!("tailwind_version `{v}` is not a version number"));
            }
            let mut pkg: serde_json::Value = serde_json::from_str(PACKAGE).expect("embedded package.json");
            pkg["dependencies"]["tailwindcss"] = v.into();
            pkg["dependencies"]["@tailwindcss/oxide"] = v.into();
            files.push(("package.json", serde_json::to_string_pretty(&pkg).expect("json")));
        }
        None => {
            files.push(("package.json", PACKAGE.to_string()));
            files.push(("package-lock.json", LOCK.to_string()));
        }
    }
    Ok(files)
}

/// The user cache: `%LOCALAPPDATA%` on Windows, else `$XDG_CACHE_HOME` or `~/.cache`.
fn cache_dir() -> Result<PathBuf, String> {
    let var = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
    if cfg!(windows) {
        return var("LOCALAPPDATA").ok_or_else(|| "LOCALAPPDATA is not set".into());
    }
    var("XDG_CACHE_HOME")
        .or_else(|| var("HOME").map(|h| h.join(".cache")))
        .ok_or_else(|| "neither XDG_CACHE_HOME nor HOME is set".into())
}

/// `npm` is a `.cmd` script on Windows, which `Command` doesn't find by its bare name.
fn npm() -> Command {
    Command::new(if cfg!(windows) { "npm.cmd" } else { "npm" })
}

/// The generator with its dependencies for `version`, installed once per
/// version into the user cache (`tailwind-typed/`).
fn install(version: Option<&str>) -> Result<PathBuf, String> {
    // Another Tailwind than the lockfile pins, if the config asks for one.
    let other = version.filter(|v| *v != pinned_version());
    let files = files(other)?;
    let hash = tailwind_typed_core::fnv1a(files.iter().map(|(_, c)| c.as_str()).collect::<String>().as_bytes());
    let dir = cache_dir()?.join("tailwind-typed").join(format!("generator-{hash:016x}"));
    let ready = |d: &Path| d.join("node_modules/.package-lock.json").is_file();
    if ready(&dir) {
        return Ok(dir);
    }
    // Installed into a directory of its own and renamed into place, so runs
    // started together never share an install.
    let tmp = dir.with_extension(std::process::id().to_string());
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(at(&tmp))?;
    for (name, content) in &files {
        std::fs::write(tmp.join(name), content).map_err(at(&tmp))?;
    }
    let what = version.map_or(String::new(), |v| format!(" for Tailwind {v}"));
    eprintln!("installing the tailwind-typed generator{what} into {} (once)", dir.display());
    let status = npm()
        .args([if other.is_none() { "ci" } else { "install" }, "--no-audit", "--no-fund", "--loglevel=error"])
        .current_dir(&tmp)
        // What npm says is not the command's output (`cargo tw dead` prints a list).
        .stdout(std::io::stderr())
        .status()
        .map_err(|e| format!("can't run npm ({e}); the generator needs Node.js and npm"));
    if !status.as_ref().is_ok_and(|s| s.success()) {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(status.err().unwrap_or_else(|| format!("npm failed in {}", tmp.display())));
    }
    if std::fs::rename(&tmp, &dir).is_err() {
        if !ready(&dir) {
            // An incomplete install (an interrupted older cargo-tw) is in the way.
            std::fs::remove_dir_all(&dir).map_err(at(&dir))?;
            std::fs::rename(&tmp, &dir).map_err(at(&dir))?;
        }
        // Otherwise another run finished first.
        let _ = std::fs::remove_dir_all(&tmp);
    }
    Ok(dir)
}

/// The generator, for the project of a config.
pub struct Generator<'a> {
    /// The project's `tailwind-typed.json`.
    config: &'a Path,
}

impl<'a> Generator<'a> {
    pub fn of(config: &'a Path) -> Generator<'a> {
        Generator { config }
    }

    /// Installs the generator for the config's `tailwind_version` (if it
    /// isn't yet) and returns where: what the other commands do on first use.
    pub fn install(&self) -> Result<PathBuf, String> {
        install(Config::read(self.config)?.tailwind_version.as_deref())
    }

    /// Writes the manifest, or with `check`, says whether it is the one a run
    /// would write; `report` lists what the legacy CSS changes. The
    /// generator's stdout and stderr pass through. Returns whether it succeeded.
    pub fn manifest(&self, check: bool, report: bool) -> Result<bool, String> {
        let flags = [(check, "--check"), (report, "--report")];
        let status = self
            .node()?
            .args(flags.iter().filter(|f| f.0).map(|f| f.1))
            .status()
            .map_err(|e| format!("can't run node: {e}"))?;
        Ok(status.success())
    }

    /// Each of `lists` (of classes) in Tailwind's order.
    pub fn order(&self, lists: &[Vec<&str>]) -> Result<Vec<Vec<String>>, String> {
        let sorted: Vec<Vec<String>> = self.query("--order", &serde_json::to_string(lists).expect("strings"))?;
        if sorted.len() != lists.len() {
            return Err(format!("--order returned {} lists for {}", sorted.len(), lists.len()));
        }
        Ok(sorted)
    }

    /// The classes of the legacy stylesheets.
    pub fn legacy_classes(&self) -> Result<Vec<String>, String> {
        self.query("--legacy-classes", "")
    }

    /// The manifest's `collisions` as they would be with the plain class
    /// strings at `strings` (per file) wrapped in `tw!`.
    pub fn collisions_wrapping(
        &self,
        strings: &BTreeMap<String, Vec<Span>>,
    ) -> Result<HashMap<String, String>, String> {
        self.query("--wrap", &serde_json::to_string(strings).expect("paths and numbers"))
    }

    /// Runs the generator with `flag` and `input` on stdin; its stdout is the answer, as JSON.
    fn query<T: serde::de::DeserializeOwned>(&self, flag: &str, input: &str) -> Result<T, String> {
        let mut child = self
            .node()?
            .arg(flag)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .map_err(|e| format!("can't run node: {e}"))?;
        let written = child.stdin.take().expect("piped").write_all(input.as_bytes());
        let out = child.wait_with_output().map_err(|e| e.to_string())?;
        // First, so that a generator that stopped before it read all of the
        // input (its own error is printed) is not reported as a broken pipe.
        if !out.status.success() {
            return Err(format!("the generator failed ({flag})"));
        }
        written.map_err(|e| e.to_string())?;
        serde_json::from_slice(&out.stdout).map_err(|e| format!("unexpected {flag} output: {e}"))
    }

    /// `node <installed generator> <config>`.
    fn node(&self) -> Result<Command, String> {
        let mut c = Command::new("node");
        c.arg(self.install()?.join("tw-manifest.mjs")).arg(self.config);
        // The generator asks this binary for the class literals of the Rust
        // sources Tailwind scans (`tw literals`, see `literal_ranges` in main.rs).
        if let Ok(exe) = std::env::current_exe() {
            c.env("CARGO_TW", exe);
        }
        Ok(c)
    }
}

#[cfg(test)]
mod tests {
    use super::{files, pinned_version, LOCK, PACKAGE};

    fn names(files: &[(&'static str, String)]) -> Vec<&'static str> {
        files.iter().map(|(name, _)| *name).collect()
    }

    #[test]
    fn the_pinned_version_installs_from_the_lockfile() {
        let lock: serde_json::Value = serde_json::from_str(LOCK).unwrap();
        assert_eq!(
            lock["packages"]["node_modules/tailwindcss"]["version"],
            pinned_version(),
            "the lockfile's Tailwind"
        );
        let files = files(None).unwrap();
        assert_eq!(names(&files), ["tw-manifest.mjs", "legacy-facts.mjs", "package.json", "package-lock.json"]);
        assert_eq!(files[2].1, PACKAGE);
        assert_eq!(files[3].1, LOCK);
    }

    #[test]
    fn another_version_is_resolved_by_npm() {
        let files = files(Some("4.2.4")).unwrap();
        // No lockfile: it pins the other version.
        assert_eq!(names(&files), ["tw-manifest.mjs", "legacy-facts.mjs", "package.json"]);
        let package: serde_json::Value = serde_json::from_str(&files[2].1).unwrap();
        let pinned: serde_json::Value = serde_json::from_str(PACKAGE).unwrap();
        assert_eq!(package["dependencies"]["tailwindcss"], "4.2.4");
        assert_eq!(package["dependencies"]["@tailwindcss/oxide"], "4.2.4");
        // The rest is as pinned.
        assert_eq!(package["dependencies"]["postcss"], pinned["dependencies"]["postcss"]);
        assert_eq!(package["type"], "module");
        assert!(super::files(Some("4.3.0-beta.1+build")).is_ok());
    }

    /// The version goes into a `package.json` that npm installs: nothing but
    /// a version number may get there (a range, a path, a URL, another package).
    #[test]
    fn a_version_must_be_a_version_number() {
        for version in ["", "4.1.5 || 3", "^4.1.5", "file:../evil", "npm:evil@1.0.0", "https://x.test/t.tgz", "4.1.5\n"]
        {
            assert_eq!(
                files(Some(version)).unwrap_err(),
                format!("tailwind_version `{version}` is not a version number"),
                "{version:?}"
            );
        }
    }
}
