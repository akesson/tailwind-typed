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
    let hash = FILES.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, (_, c)| {
        c.bytes().fold(h, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
    });
    let cache = std::env::var_os("XDG_CACHE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
        .ok_or("neither XDG_CACHE_HOME nor HOME is set")?;
    let dir = cache.join("tailwind-typed").join(format!("generator-{hash:016x}"));
    if dir.join("node_modules/.package-lock.json").is_file() {
        return Ok(dir);
    }
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    for (name, content) in FILES {
        std::fs::write(dir.join(name), content).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    eprintln!("installing the tailwind-typed generator into {} (once)", dir.display());
    let status = Command::new("npm")
        .args(["ci", "--no-audit", "--no-fund", "--loglevel=error"])
        .current_dir(&dir)
        .status()
        .map_err(|e| format!("can't run npm ({e}); the generator needs Node.js and npm"))?;
    if !status.success() {
        return Err(format!("npm ci failed in {}", dir.display()));
    }
    Ok(dir)
}

/// Runs the generator with stdout/stderr passed through; returns success.
pub fn run(config: &Path, flags: &[&str]) -> Result<bool, String> {
    let dir = install()?;
    let status = node(&dir)?.arg(config).args(flags).status().map_err(|e| format!("can't run node: {e}"))?;
    Ok(status.success())
}

/// Runs the generator with `input` on stdin and returns its stdout.
pub fn query(config: &Path, flag: &str, input: &str) -> Result<String, String> {
    let dir = install()?;
    let mut child = node(&dir)?
        .arg(config)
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

fn node(dir: &Path) -> Result<Command, String> {
    let mut c = Command::new("node");
    c.arg(dir.join("tw-manifest.mjs"));
    Ok(c)
}
