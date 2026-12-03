//! Runs the Node generator, which is embedded in this binary. Tailwind's
//! design system only exists as JavaScript, so the facts must come from Node.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const FILES: [(&str, &str); 3] = [
    ("tw-manifest.mjs", include_str!("../../../generator/tw-manifest.mjs")),
    ("package.json", include_str!("../../../generator/package.json")),
    ("package-lock.json", include_str!("../../../generator/package-lock.json")),
];

/// The generator with its pinned dependencies, installed once per version
/// into the user cache (`$XDG_CACHE_HOME` or `~/.cache`, `tailwind-typed/`).
fn install() -> Result<PathBuf, String> {
    let hash = tailwind_typed_core::fnv1a(FILES.map(|(_, c)| c).concat().as_bytes());
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").filter(|h| !h.is_empty()).map(|h| PathBuf::from(h).join(".cache")))
        .ok_or("neither XDG_CACHE_HOME nor HOME is set")?;
    let dir = cache.join("tailwind-typed").join(format!("generator-{hash:016x}"));
    let ready = |d: &Path| d.join("node_modules/.package-lock.json").is_file();
    if ready(&dir) {
        return Ok(dir);
    }
    // Installed into a directory of its own and renamed into place, so runs
    // started together never share an `npm ci`.
    let tmp = dir.with_extension(std::process::id().to_string());
    let _ = std::fs::remove_dir_all(&tmp);
    std::fs::create_dir_all(&tmp).map_err(io(&tmp))?;
    for (name, content) in FILES {
        std::fs::write(tmp.join(name), content).map_err(io(&tmp))?;
    }
    eprintln!("installing the tailwind-typed generator into {} (once)", dir.display());
    let status = Command::new("npm")
        .args(["ci", "--no-audit", "--no-fund", "--loglevel=error"])
        .current_dir(&tmp)
        .status()
        .map_err(|e| format!("can't run npm ({e}); the generator needs Node.js and npm"));
    if !status.as_ref().is_ok_and(|s| s.success()) {
        let _ = std::fs::remove_dir_all(&tmp);
        return Err(status.err().unwrap_or_else(|| format!("npm ci failed in {}", tmp.display())));
    }
    if std::fs::rename(&tmp, &dir).is_err() {
        if !ready(&dir) {
            // An incomplete install (an interrupted older cargo-tw) is in the way.
            std::fs::remove_dir_all(&dir).map_err(io(&dir))?;
            std::fs::rename(&tmp, &dir).map_err(io(&dir))?;
        }
        // Otherwise another run finished first.
        let _ = std::fs::remove_dir_all(&tmp);
    }
    Ok(dir)
}

fn io(p: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{}: {e}", p.display())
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
    let mut c = Command::new("node");
    c.arg(install()?.join("tw-manifest.mjs")).arg(config);
    Ok(c)
}
