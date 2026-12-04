//! Which project a directory's code belongs to, and where that project's
//! manifest is. The macro and `cargo tw` both ask here, so they agree.
//!
//! A project is a `tailwind-typed.json` with its manifest. A
//! `tailwind-typed.json` that holds only `"project": "<path>"` is a link: the
//! code under it belongs to the project at that path (a crate that is compiled
//! into one app but lives outside the app's directory).

use std::path::{Component, Path, PathBuf};

use crate::MANIFEST_FILE;

/// The config's file name.
pub const CONFIG_FILE: &str = "tailwind-typed.json";

/// The key that makes a `tailwind-typed.json` a link.
const LINK_KEY: &str = "project";

/// The project some code belongs to.
#[derive(Debug, PartialEq)]
pub struct Project {
    /// The project's config; `None` when a manifest was found without one.
    pub config: Option<PathBuf>,
    /// Where the project's manifest is (it may not exist yet).
    pub manifest: PathBuf,
    /// The link that led to the project, if one did.
    pub link: Option<PathBuf>,
}

fn read(config: &Path) -> Result<serde_json::Value, String> {
    let at = |e: &dyn std::fmt::Display| format!("{}: {e}", config.display());
    serde_json::from_str(&std::fs::read_to_string(config).map_err(|e| at(&e))?).map_err(|e| at(&e))
}

/// `p` without `.` and `..` components (as written: symlinks are not followed).
fn normalize(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir if matches!(out.components().next_back(), Some(Component::Normal(_))) => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

/// `to` as seen from the directory `from`, with `..` where it is outside; `to`
/// as it is when they share no more than the filesystem root (or not even
/// that: another drive). For messages.
pub fn relative(from: &Path, to: &Path) -> PathBuf {
    let shared = from.components().zip(to.components()).take_while(|(a, b)| a == b).count();
    if shared <= 1 && to.strip_prefix(from).is_err() {
        return to.to_path_buf();
    }
    let up = from.components().skip(shared).map(|_| Component::ParentDir);
    let path: PathBuf = up.chain(to.components().skip(shared)).collect();
    if path.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        path
    }
}

/// The project config that `config` stands for, with its content: `config`
/// itself, or for a link, the config it names (a `tailwind-typed.json`, or the
/// directory of one).
pub fn resolve_config(config: &Path) -> Result<(PathBuf, serde_json::Value), String> {
    let cfg = read(config)?;
    let Some(target) = cfg.get(LINK_KEY) else { return Ok((config.to_path_buf(), cfg)) };
    let fail = |what: &str| Err(format!("{}: {what}", config.display()));
    let Some(target) = target.as_str() else { return fail("\"project\" must be a path") };
    if cfg.as_object().is_some_and(|o| o.len() > 1) {
        return fail(
            "a config with \"project\" is a link to that project and can't have settings of its own; \
             move them to the project's tailwind-typed.json",
        );
    }
    let dir = config.parent().unwrap_or(Path::new(""));
    let mut target = normalize(&dir.join(target));
    if target.is_dir() {
        target.push(CONFIG_FILE);
    }
    if !target.is_file() {
        return fail(&format!("\"project\" names {}, which does not exist", target.display()));
    }
    let cfg = read(&target)?;
    if cfg.get(LINK_KEY).is_some() {
        return fail(&format!("\"project\" names {}, which is a link itself", target.display()));
    }
    Ok((target, cfg))
}

/// Where the project of `config` (with content `cfg`) keeps its manifest:
/// `"manifest"` relative to the config, as the generator reads it (`~/…` is
/// under the home directory), or `tw-manifest.json` next to the config.
pub fn manifest_path(config: &Path, cfg: &serde_json::Value) -> PathBuf {
    let dir = config.parent().unwrap_or(Path::new(""));
    let rel = cfg.get("manifest").and_then(|v| v.as_str()).unwrap_or(MANIFEST_FILE);
    match (rel.strip_prefix("~/"), std::env::var_os("HOME")) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => normalize(&dir.join(rel)),
    }
}

/// The project of the code in `dir`: decided by the nearest directory, `dir`
/// or a parent, that has a `tailwind-typed.json` (a project or a link to one)
/// or a `tw-manifest.json`. `None` if there is none.
pub fn project_of(dir: &Path) -> Result<Option<Project>, String> {
    for d in dir.ancestors() {
        let config = d.join(CONFIG_FILE);
        if config.is_file() {
            let (project, cfg) = resolve_config(&config)?;
            let link = (project != config).then_some(config);
            return Ok(Some(Project { manifest: manifest_path(&project, &cfg), config: Some(project), link }));
        }
        let manifest = d.join(MANIFEST_FILE);
        if manifest.is_file() {
            return Ok(Some(Project { config: None, manifest, link: None }));
        }
    }
    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A fresh directory tree: `files` are (path, content).
    fn tree(name: &str, files: &[(&str, &str)]) -> PathBuf {
        let root = std::env::temp_dir().join(format!("tailwind-typed-project-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (path, content) in files {
            let path = root.join(path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, content).unwrap();
        }
        root
    }

    #[test]
    fn the_nearest_config_or_manifest_decides() {
        let root = tree(
            "nearest",
            &[
                ("tailwind-typed.json", "{}"),
                ("tw-manifest.json", "{}"),
                ("apps/shop/tailwind-typed.json", r#"{ "manifest": "gen/m.json" }"#),
                ("apps/shop/src/main.rs", ""),
                ("crates/ui/src/lib.rs", ""),
                ("bare/tw-manifest.json", "{}"),
                ("bare/src/lib.rs", ""),
            ],
        );
        let of = |dir: &str| project_of(&root.join(dir)).unwrap().unwrap();
        let ui = of("crates/ui");
        assert_eq!(ui.config, Some(root.join("tailwind-typed.json")));
        assert_eq!(ui.manifest, root.join("tw-manifest.json"));
        // The app's own config decides, though its manifest isn't generated
        // yet and a parent has one.
        let shop = of("apps/shop/src");
        assert_eq!(shop.config, Some(root.join("apps/shop/tailwind-typed.json")));
        assert_eq!(shop.manifest, root.join("apps/shop/gen/m.json"));
        assert_eq!(of("bare/src"), Project { config: None, manifest: root.join("bare/tw-manifest.json"), link: None });
        assert_eq!(project_of(Path::new("/")).unwrap(), None);
    }

    #[test]
    fn relative_paths_go_up_where_needed() {
        let rel = |from: &str, to: &str| relative(Path::new(from), Path::new(to)).to_string_lossy().replace('\\', "/");
        assert_eq!(rel("/ws/apps/shop", "/ws/apps/shop/src/main.rs"), "src/main.rs");
        assert_eq!(rel("/ws/crates/pages/cart", "/ws/apps/shop/src/main.rs"), "../../../apps/shop/src/main.rs");
        assert_eq!(rel("/ws", "/ws"), ".");
        assert_eq!(rel("/ws", "/elsewhere/x.rs"), "/elsewhere/x.rs");
        assert_eq!(rel("", "src/main.rs"), "src/main.rs");
    }

    #[test]
    fn a_link_names_another_project() {
        let root = tree(
            "link",
            &[
                ("tailwind-typed.json", "{}"),
                ("apps/shop/tailwind-typed.json", "{}"),
                ("crates/pages/tailwind-typed.json", r#"{ "project": "../../apps/shop" }"#),
                ("crates/pages/cart/src/lib.rs", ""),
                ("crates/file/tailwind-typed.json", r#"{ "project": "../../apps/shop/tailwind-typed.json" }"#),
                ("crates/gone/tailwind-typed.json", r#"{ "project": "../../apps/nowhere" }"#),
                ("crates/chain/tailwind-typed.json", r#"{ "project": "../pages" }"#),
                ("crates/both/tailwind-typed.json", r#"{ "project": "../../apps/shop", "input": "a.css" }"#),
            ],
        );
        let shop = root.join("apps/shop/tailwind-typed.json");
        for (dir, link) in [("crates/pages/cart/src", "crates/pages"), ("crates/file", "crates/file")] {
            let p = project_of(&root.join(dir)).unwrap().unwrap();
            assert_eq!(p.config.as_ref(), Some(&shop), "{dir}");
            assert_eq!(p.manifest, root.join("apps/shop/tw-manifest.json"), "{dir}");
            assert_eq!(p.link, Some(root.join(link).join(CONFIG_FILE)), "{dir}");
        }
        let error = |dir: &str| project_of(&root.join(dir)).unwrap_err();
        assert!(error("crates/gone").contains("which does not exist"), "{}", error("crates/gone"));
        assert!(error("crates/chain").contains("is a link itself"), "{}", error("crates/chain"));
        assert!(error("crates/both").contains("can't have settings of its own"), "{}", error("crates/both"));
    }
}
