//! What `cargo tw` reads of a project's `tailwind-typed.json`. The generator
//! reads these settings too, and the rest: how it reads them is the rule.

use std::path::{Path, PathBuf};

use serde_json::Value;
use tailwind_typed_core::{project, Manifest};

use crate::at;

/// A project's settings, with the files they name (see [`project::config_path`]).
#[derive(Debug, PartialEq)]
pub struct Config {
    /// `tailwind_version`: the Tailwind to generate with, if set.
    pub tailwind_version: Option<String>,
    /// `input`: the stylesheet that imports Tailwind.
    pub input: Option<PathBuf>,
    /// `manifest`, or `tw-manifest.json` next to the config.
    pub manifest: PathBuf,
    /// `inline`: the file that `cargo tw inline` writes.
    pub inline: Option<PathBuf>,
    /// `lint`: whether `cargo tw check` runs `cargo tw lint`.
    pub lint: bool,
}

impl Config {
    /// Reads the project config at `path` (not a link). A setting of another
    /// type than it takes is an error: `"lint": "true"` is not read as no lint.
    pub fn read(path: &Path) -> Result<Config, String> {
        let json: Value = serde_json::from_str(&std::fs::read_to_string(path).map_err(at(path))?).map_err(at(path))?;
        let wrong = |key: &str, takes: &str, found: &Value| {
            format!("{}: \"{key}\" must be {takes}, not {found}", path.display())
        };
        // As for the generator: `null`, `false` and `""` are unset.
        let string = |key: &str| match json.get(key) {
            None | Some(Value::Null | Value::Bool(false)) => Ok(None),
            Some(Value::String(s)) => Ok(Some(s.as_str()).filter(|s| !s.is_empty())),
            Some(other) => Err(wrong(key, "a string", other)),
        };
        let file = |key: &str| Ok::<_, String>(string(key)?.map(|rel| project::config_path(path, rel)));
        // Where it is, is for `manifest_path` to say, as for the macro. The
        // generator takes a string or nothing, and anything else stops it.
        if let Some(other) = json.get("manifest").filter(|v| !(v.is_null() || v.is_string())) {
            return Err(wrong("manifest", "a string", other));
        }
        Ok(Config {
            tailwind_version: string("tailwind_version")?.map(str::to_string),
            input: file("input")?,
            manifest: project::manifest_path(path, &json),
            inline: file("inline")?,
            lint: match json.get("lint") {
                None | Some(Value::Null) => false,
                Some(Value::Bool(lint)) => *lint,
                Some(other) => return Err(wrong("lint", "true or false", other)),
            },
        })
    }

    /// The project's manifest, if it exists; an error if it is stale: a
    /// source changed (which `tw!` reports too) or a legacy stylesheet did
    /// (which only `cargo tw` checks).
    pub fn load_manifest(&self) -> Result<Option<Manifest>, String> {
        let path = &self.manifest;
        let Ok(json) = std::fs::read_to_string(path) else { return Ok(None) };
        let manifest = Manifest::from_json(&json).map_err(at(path))?;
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
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(name: &str, json: &str) -> Result<Config, String> {
        let dir = std::env::temp_dir().join(format!("cargo-tw-config-{}-{name}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tailwind-typed.json");
        std::fs::write(&path, json).unwrap();
        let config = Config::read(&path).map_err(|e| e.replace(&path.display().to_string(), "<config>"));
        std::fs::remove_dir_all(&dir).unwrap();
        config
    }

    #[test]
    fn reads_settings_as_the_generator_does() {
        let unset = read("unset", r#"{ "inline": false, "tailwind_version": "", "lint": null }"#).unwrap();
        assert_eq!((unset.tailwind_version, unset.input, unset.inline, unset.lint), (None, None, None, false));
        assert!(unset.manifest.ends_with("tw-manifest.json"));

        let set = read(
            "set",
            r#"{ "tailwind_version": "4.2.4", "input": "css/app.css", "manifest": "gen/m.json", "inline": "gen/tw.css", "lint": true }"#,
        )
        .unwrap();
        assert_eq!(set.tailwind_version.as_deref(), Some("4.2.4"));
        assert!(set.input.unwrap().ends_with("css/app.css"));
        assert!(set.manifest.ends_with("gen/m.json"));
        assert!(set.inline.unwrap().ends_with("gen/tw.css"));
        assert!(set.lint);
    }

    #[test]
    fn a_setting_of_the_wrong_type_is_an_error() {
        assert_eq!(
            read("lint", r#"{ "lint": "true" }"#).unwrap_err(),
            r#"<config>: "lint" must be true or false, not "true""#
        );
        assert_eq!(
            read("inline", r#"{ "inline": true }"#).unwrap_err(),
            r#"<config>: "inline" must be a string, not true"#
        );
        assert_eq!(
            read("manifest", r#"{ "manifest": false }"#).unwrap_err(),
            r#"<config>: "manifest" must be a string, not false"#
        );
        assert!(read("manifest-null", r#"{ "manifest": null }"#).unwrap().manifest.ends_with("tw-manifest.json"));
        assert_eq!(
            read("version", r#"{ "tailwind_version": 4 }"#).unwrap_err(),
            r#"<config>: "tailwind_version" must be a string, not 4"#
        );
    }
}
