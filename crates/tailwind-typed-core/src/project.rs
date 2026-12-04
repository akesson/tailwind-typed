//! Which project a directory's code belongs to, and where that project's
//! manifest is. The macro and `cargo tw` both ask here, so they agree.
//!
//! A project is a `tailwind-typed.json` with its manifest. A
//! `tailwind-typed.json` that holds only `"project": "<path>"` is a link: the
//! code under it belongs to the project at that path (a crate that is compiled
//! into one app but lives outside the app's directory). With a list of paths
//! it belongs to each of those projects (a crate that several apps compile).

use std::path::{Component, Path, PathBuf};

use crate::MANIFEST_FILE;

/// The config's file name.
pub const CONFIG_FILE: &str = "tailwind-typed.json";

/// The key that makes a `tailwind-typed.json` a link.
const LINK_KEY: &str = "project";

/// A project some code belongs to.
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

/// The project configs that `config` stands for, each with its content:
/// `config` itself, or for a link, the configs it names (each a
/// `tailwind-typed.json`, or the directory of one).
pub fn resolve_config(config: &Path) -> Result<Vec<(PathBuf, serde_json::Value)>, String> {
    let cfg = read(config)?;
    let Some(targets) = cfg.get(LINK_KEY) else { return Ok(vec![(config.to_path_buf(), cfg)]) };
    let fail = |what: &str| Err(format!("{}: {what}", config.display()));
    let targets: Vec<&str> = match targets {
        serde_json::Value::String(one) => vec![one],
        serde_json::Value::Array(list) if !list.is_empty() => {
            match list.iter().map(serde_json::Value::as_str).collect::<Option<_>>() {
                Some(paths) => paths,
                None => return fail("\"project\" must be a path or a list of paths"),
            }
        }
        _ => return fail("\"project\" must be a path or a list of paths"),
    };
    if cfg.as_object().is_some_and(|o| o.len() > 1) {
        return fail(
            "a config with \"project\" is a link to that project and can't have settings of its own; \
             move them to the project's tailwind-typed.json",
        );
    }
    let dir = config.parent().unwrap_or(Path::new(""));
    let mut projects: Vec<(PathBuf, serde_json::Value)> = Vec::new();
    for target in targets {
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
        if !projects.iter().any(|(p, _)| *p == target) {
            projects.push((target, cfg));
        }
    }
    Ok(projects)
}

/// Where the project of `config` (with content `cfg`) keeps its manifest:
/// `"manifest"` relative to the config, as the generator reads it (`~/…` is
/// under the home directory), or `tw-manifest.json` next to the config.
pub fn manifest_path(config: &Path, cfg: &serde_json::Value) -> PathBuf {
    config_path(config, cfg.get("manifest").and_then(|v| v.as_str()).unwrap_or(MANIFEST_FILE))
}

/// The file a path in `config` names (`"manifest"`, `"input"`, `"inline"`),
/// as the generator reads it: relative to the config, or `~/…` under the
/// home directory. Without `HOME` the generator stops; here `~` is then a
/// directory next to the config, which nothing creates.
pub fn config_path(config: &Path, rel: &str) -> PathBuf {
    let dir = config.parent().unwrap_or(Path::new(""));
    match (rel.strip_prefix("~/"), std::env::var_os("HOME").filter(|home| !home.is_empty())) {
        (Some(rest), Some(home)) => PathBuf::from(home).join(rest),
        _ => normalize(&dir.join(rel)),
    }
}

/// The projects of the code in `dir`: decided by the nearest directory, `dir`
/// or a parent, that has a `tailwind-typed.json` (a project, or a link to one
/// or several) or a `tw-manifest.json`. Empty if there is none.
pub fn projects_of(dir: &Path) -> Result<Vec<Project>, String> {
    for d in dir.ancestors() {
        let config = d.join(CONFIG_FILE);
        if config.is_file() {
            return Ok(resolve_config(&config)?
                .into_iter()
                .map(|(project, cfg)| Project {
                    manifest: manifest_path(&project, &cfg),
                    link: (project != config).then(|| config.clone()),
                    config: Some(project),
                })
                .collect());
        }
        let manifest = d.join(MANIFEST_FILE);
        if manifest.is_file() {
            return Ok(vec![Project { config: None, manifest, link: None }]);
        }
    }
    Ok(Vec::new())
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
        let of = |dir: &str| {
            let mut projects = projects_of(&root.join(dir)).unwrap();
            assert_eq!(projects.len(), 1, "{dir}");
            projects.remove(0)
        };
        let ui = of("crates/ui");
        assert_eq!(ui.config, Some(root.join("tailwind-typed.json")));
        assert_eq!(ui.manifest, root.join("tw-manifest.json"));
        // The app's own config decides, though its manifest isn't generated
        // yet and a parent has one.
        let shop = of("apps/shop/src");
        assert_eq!(shop.config, Some(root.join("apps/shop/tailwind-typed.json")));
        assert_eq!(shop.manifest, root.join("apps/shop/gen/m.json"));
        assert_eq!(of("bare/src"), Project { config: None, manifest: root.join("bare/tw-manifest.json"), link: None });
        assert_eq!(projects_of(Path::new("/")).unwrap(), []);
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
                ("apps/admin/tailwind-typed.json", r#"{ "manifest": "gen/m.json" }"#),
                // compiled into two apps, and into what all apps share
                (
                    "crates/shared/tailwind-typed.json",
                    r#"{ "project": ["../../apps/shop", "../../apps/admin/tailwind-typed.json", "../../apps/shop/", "../.."] }"#,
                ),
                ("crates/empty/tailwind-typed.json", r#"{ "project": [] }"#),
                ("crates/number/tailwind-typed.json", r#"{ "project": ["../../apps/shop", 1] }"#),
            ],
        );
        let shop = root.join("apps/shop/tailwind-typed.json");
        for (dir, link) in [("crates/pages/cart/src", "crates/pages"), ("crates/file", "crates/file")] {
            let [p] = &projects_of(&root.join(dir)).unwrap()[..] else { panic!("{dir}: one project") };
            assert_eq!(p.config.as_ref(), Some(&shop), "{dir}");
            assert_eq!(p.manifest, root.join("apps/shop/tw-manifest.json"), "{dir}");
            assert_eq!(p.link, Some(root.join(link).join(CONFIG_FILE)), "{dir}");
        }
        // Each project once, in the order written.
        let shared = projects_of(&root.join("crates/shared")).unwrap();
        let link = Some(root.join("crates/shared").join(CONFIG_FILE));
        assert_eq!(
            shared,
            [
                Project {
                    config: Some(shop.clone()),
                    manifest: root.join("apps/shop/tw-manifest.json"),
                    link: link.clone()
                },
                Project {
                    config: Some(root.join("apps/admin/tailwind-typed.json")),
                    manifest: root.join("apps/admin/gen/m.json"),
                    link: link.clone(),
                },
                Project {
                    config: Some(root.join("tailwind-typed.json")),
                    manifest: root.join("tw-manifest.json"),
                    link
                },
            ]
        );
        let error = |dir: &str| projects_of(&root.join(dir)).unwrap_err();
        assert!(error("crates/empty").contains("a path or a list of paths"), "{}", error("crates/empty"));
        assert!(error("crates/number").contains("a path or a list of paths"), "{}", error("crates/number"));
        assert!(error("crates/gone").contains("which does not exist"), "{}", error("crates/gone"));
        assert!(error("crates/chain").contains("is a link itself"), "{}", error("crates/chain"));
        assert!(error("crates/both").contains("can't have settings of its own"), "{}", error("crates/both"));
    }
}
