//! Runs the Node generator, which is embedded in this binary. Tailwind's
//! design system only exists as JavaScript, so the facts must come from Node.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use crate::at;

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

/// `tailwind_version` from the config, if set.
fn configured_version(config: &Path) -> Result<Option<String>, String> {
    Ok(crate::read_config(config)?.get("tailwind_version").and_then(|v| v.as_str()).map(str::to_string))
}

/// The files to install: the pinned lockfile for the pinned version; for
/// another version, `package.json` with `tailwindcss` and `@tailwindcss/oxide`
/// set to it, resolved by npm.
fn files(version: Option<&str>) -> Result<Vec<(&'static str, String)>, String> {
    let mut files = vec![("tw-manifest.mjs", SCRIPT.to_string()), ("legacy-facts.mjs", LEGACY_FACTS.to_string())];
    match version {
        Some(v) if v != pinned_version() => {
            if !v.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+')) {
                return Err(format!("tailwind_version `{v}` is not a version number"));
            }
            let mut pkg: serde_json::Value = serde_json::from_str(PACKAGE).expect("embedded package.json");
            pkg["dependencies"]["tailwindcss"] = v.into();
            pkg["dependencies"]["@tailwindcss/oxide"] = v.into();
            files.push(("package.json", serde_json::to_string_pretty(&pkg).expect("json")));
        }
        _ => {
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
    let files = files(version)?;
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
    let locked = files.iter().any(|(n, _)| *n == "package-lock.json");
    let what = version.map_or(String::new(), |v| format!(" for Tailwind {v}"));
    eprintln!("installing the tailwind-typed generator{what} into {} (once)", dir.display());
    let status = npm()
        .args([if locked { "ci" } else { "install" }, "--no-audit", "--no-fund", "--loglevel=error"])
        .current_dir(&tmp)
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

/// Installs the generator for the config's `tailwind_version` (if it isn't
/// yet) and returns where: what the other commands do on first use.
pub fn install_for(config: &Path) -> Result<PathBuf, String> {
    install(configured_version(config)?.as_deref())
}

/// Runs the generator with stdout/stderr passed through; returns success.
pub fn run(config: &Path, flags: &[&str]) -> Result<bool, String> {
    let status = generator(config)?.args(flags).status().map_err(|e| format!("can't run node: {e}"))?;
    Ok(status.success())
}

/// Runs the generator with `input` on stdin and returns its stdout.
pub fn query(config: &Path, flag: &str, input: &str) -> Result<String, String> {
    let mut child = generator(config)?
        .arg(flag)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .map_err(|e| format!("can't run node: {e}"))?;
    child.stdin.take().expect("piped").write_all(input.as_bytes()).map_err(|e| e.to_string())?;
    let out = child.wait_with_output().map_err(|e| e.to_string())?;
    if !out.status.success() {
        return Err(format!("the generator failed ({flag})"));
    }
    String::from_utf8(out.stdout).map_err(|e| e.to_string())
}

/// `node <installed generator> <config>`.
fn generator(config: &Path) -> Result<Command, String> {
    let version = configured_version(config)?;
    let mut c = Command::new("node");
    c.arg(install(version.as_deref())?.join("tw-manifest.mjs")).arg(config);
    // The generator asks this binary for the class literals of the Rust
    // sources Tailwind scans (`tw literals`, see `literal_ranges` in main.rs).
    if let Ok(exe) = std::env::current_exe() {
        c.env("CARGO_TW", exe);
    }
    Ok(c)
}
