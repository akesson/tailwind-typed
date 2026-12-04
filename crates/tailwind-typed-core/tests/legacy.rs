//! What a manifest takes from a legacy stylesheet (`legacy::facts`), and that
//! a manifest is stale only when that changes.

use tailwind_typed_core::{legacy, Manifest};

const FIXTURE: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixture");

/// The cases the generator's `legacy-facts.mjs` is tested with too
/// (`legacy-facts.test.mjs`): the two must read a stylesheet alike.
#[test]
fn facts_are_what_the_generator_reads() {
    let cases: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(format!("{FIXTURE}/legacy-facts.json")).unwrap()).unwrap();
    let shared = |n: &str| n == "flex" || n == "p-2";
    for case in cases.as_array().unwrap() {
        let facts =
            legacy::facts(case["css"].as_str().unwrap().as_bytes(), shared, |n| shared(n) || n.starts_with("text-"));
        let facts = facts.map(|f| String::from_utf8(f).unwrap());
        assert_eq!(facts.as_deref(), case["facts"].as_str(), "{}", case["name"]);
    }
}

fn manifest() -> Manifest {
    Manifest::from_json(&std::fs::read_to_string(format!("{FIXTURE}/tw-manifest.json")).unwrap()).unwrap()
}

/// The fixture's legacy stylesheet with `edit` applied, in a directory of its
/// own, and whether the fixture's manifest is stale there.
fn stale_after(name: &str, edit: impl Fn(String) -> String) -> bool {
    let dir = std::env::temp_dir().join(format!("tw-legacy-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let css = std::fs::read_to_string(format!("{FIXTURE}/legacy.css")).unwrap();
    std::fs::write(dir.join("legacy.css"), edit(css)).unwrap();
    let m = manifest();
    let stale = m.stale_inputs(&dir);
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(stale.iter().all(|s| *s == "legacy.css"), "{stale:?}");
    !stale.is_empty()
}

#[test]
fn a_legacy_stylesheet_is_tracked_by_what_the_manifest_takes_from_it() {
    let m = manifest();
    assert!(m.legacy.contains_key("legacy.css") && !m.inputs.contains_key("legacy.css"), "{:?}", m.legacy);
    assert!(m.input_paths().any(|p| p == "legacy.css"));

    assert!(!stale_after("same", |css| css));
    // A release build of the stylesheet: no source map, other line endings.
    assert!(!stale_after("map", |css| css.replace('\n', "\r\n")
        + "\n/*# sourceMappingURL=data:application/json;base64,e30= */\n"));
    // Rules for classes Tailwind doesn't have.
    assert!(!stale_after("other", |css| css.replace("border: 2px solid", "border: 3px dashed; padding: 1px")
        + ".card__title { padding: 4px; }\n@media print { .sidebar { display: none } }\n"));

    // A rule of a class Tailwind has too: `.flex` and `.p-2` are in the fixture.
    assert!(stale_after("shared", |css| css.replace(".flex { display: flex; }", ".flex { display: inline-flex; }")));
    assert!(stale_after("removed", |css| css.replace(".p-2 { padding: calc(2 * var(--space-100)); }", "")));
    assert!(stale_after("new", |css| css + ".card.items-center { align-items: center }\n"));
    // A custom property, and one that a rule now reads.
    assert!(stale_after("var", |css| css.replace("--space-100: 0.25rem", "--space-100: 0.5rem")));
    assert!(stale_after("local", |css| css + ".sidebar { --width: 10rem }\n"));
    assert!(stale_after("read", |css| css + ".sidebar { width: var(--overflow) }\n"));
    // A class that was only inside `:not()` gets a rule.
    assert!(stale_after("negated", |css| css + ".bg-transparent { background-color: red !important; }\n"));
    // A new class that Tailwind may have (`text` is a root), whatever its rule says.
    assert!(stale_after("candidate", |css| css + ".text-muted { color: gray }\n"));
    // A stylesheet that can't be read.
    assert!(stale_after("unclosed", |css| css + ".sidebar { color: red\n"));
}

/// With legacy classes allowed in `tw!`, their names are in the manifest:
/// a new one is a change.
#[test]
fn every_class_name_counts_when_legacy_classes_are_allowed() {
    let mut m = manifest();
    let css = std::fs::read(format!("{FIXTURE}/legacy.css")).unwrap();
    let with = |m: &Manifest, more: &str| m.legacy_digest(&[&css[..], more.as_bytes()].concat()).unwrap();
    assert_eq!(with(&m, ""), with(&m, ".card__title { padding: 4px }"));
    m.config.as_mut().unwrap().fields.insert("allow_legacy_classes".into(), true.into());
    assert_ne!(with(&m, ""), with(&m, ".card__title { padding: 4px }"));
    assert_eq!(with(&m, ""), with(&m, ".card { padding: 4px }"));
}

/// A manifest of the format before `legacy` is read as it is (its legacy
/// stylesheet is an input), and so is the one before `modifiers`; one of a
/// later format is refused.
#[test]
fn the_previous_manifest_formats_are_read() {
    let json = std::fs::read_to_string(format!("{FIXTURE}/tw-manifest.json")).unwrap();
    assert!(json.contains("\"version\": 5,"));
    for earlier in [3, 4] {
        let earlier = json.replacen("\"version\": 5,", &format!("\"version\": {earlier},"), 1);
        assert!(Manifest::from_json(&earlier).is_ok());
    }
    for other in [2, 6] {
        let error = Manifest::from_json(&json.replacen("\"version\": 5,", &format!("\"version\": {other},"), 1));
        assert!(error.is_err_and(|e| e.contains(&format!("format version {other}"))));
    }
}

/// The file a build keeps of what the manifest takes from the legacy
/// stylesheets it writes is rewritten when an edit to one of them matters to
/// the manifest, and only then; it speaks for those stylesheets only.
#[test]
fn the_digests_file_changes_only_with_what_the_manifest_takes() {
    use tailwind_typed_core::{legacy_digests, legacy_digests_path, project::write_legacy_digests};
    let dir = std::env::temp_dir().join(format!("tw-legacy-{}-digests", std::process::id()));
    std::fs::create_dir_all(dir.join("app")).unwrap();
    for file in ["tailwind-typed.json", "legacy.css"] {
        std::fs::copy(format!("{FIXTURE}/{file}"), dir.join(file)).unwrap();
    }
    // The fixture's manifest with a second legacy stylesheet, which nobody writes digests for.
    let fixture = std::fs::read_to_string(format!("{FIXTURE}/tw-manifest.json")).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&fixture).unwrap();
    json["legacy"]["vendor.css"] = "6246b5d6".into();
    std::fs::write(dir.join("tw-manifest.json"), json.to_string()).unwrap();
    std::fs::write(dir.join("vendor.css"), ".vendor { color: red }\n").unwrap();
    // A crate elsewhere that belongs to the project.
    std::fs::write(dir.join("app/tailwind-typed.json"), r#"{ "project": ".." }"#).unwrap();
    let path = legacy_digests_path(&dir.join("tw-manifest.json"));
    assert_eq!(path, dir.join("tw-manifest.json.legacy"));
    let css = std::fs::read_to_string(dir.join("legacy.css")).unwrap();
    let ours = [dir.join("legacy.css")];
    let edit = |css: &str| {
        std::fs::write(dir.join("legacy.css"), css).unwrap();
        // By the link, by the config and by its directory.
        write_legacy_digests(dir.join("app"), &ours).unwrap();
        write_legacy_digests(dir.join("tailwind-typed.json"), &ours).unwrap();
        assert_eq!(write_legacy_digests(&dir, &[dir.join("app/../legacy.css")]).unwrap(), std::slice::from_ref(&path));
        (std::fs::read_to_string(&path).unwrap(), std::fs::metadata(&path).unwrap().modified().unwrap())
    };

    let (first, written) = edit(&css);
    let m = manifest();
    assert_eq!(first, format!("{} legacy.css\n", m.legacy["legacy.css"]), "as the manifest was generated from");
    assert_eq!(legacy_digests(&first).collect::<Vec<_>>(), [("legacy.css", m.legacy["legacy.css"].as_str())]);

    // Cargo goes by the file's time: an edit that doesn't matter must not touch it.
    std::thread::sleep(std::time::Duration::from_millis(20));
    assert_eq!(edit(&format!("{css}.card__title {{ padding: 4px }}\n")), (first.clone(), written));

    let (changed, _) = edit(&format!("{css}.flex {{ display: inline-flex }}\n"));
    assert_ne!(changed, first);
    assert_eq!(std::fs::read_dir(&dir).unwrap().count(), 6, "nothing else is left behind");

    // Another writer's stylesheet: what the file says of ours stays.
    write_legacy_digests(&dir, &[dir.join("vendor.css")]).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), format!("{changed}6246b5d6 vendor.css\n"));

    // A stylesheet that isn't built yet, and one that isn't a stylesheet.
    std::fs::remove_file(dir.join("legacy.css")).unwrap();
    write_legacy_digests(&dir, &ours).unwrap();
    assert_eq!(std::fs::read_to_string(&path).unwrap(), "- legacy.css\n6246b5d6 vendor.css\n");
    assert_eq!(edit(".flex { display: inline-flex").0, "? legacy.css\n6246b5d6 vendor.css\n");

    // A path that is no legacy stylesheet of the project is a mistake.
    let error = write_legacy_digests(&dir, &[dir.join("other.css")]).unwrap_err();
    assert!(error.contains("other.css is not a legacy stylesheet of"), "{error}");

    // No manifest, no file.
    std::fs::remove_file(&path).unwrap();
    std::fs::remove_file(dir.join("tw-manifest.json")).unwrap();
    assert_eq!(write_legacy_digests(&dir, &ours).unwrap(), [] as [std::path::PathBuf; 0]);
    assert!(!path.exists());
    std::fs::remove_dir_all(&dir).unwrap();
}
