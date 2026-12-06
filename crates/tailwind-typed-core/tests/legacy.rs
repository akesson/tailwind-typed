//! What a manifest takes from a legacy stylesheet (`legacy::facts`), and that
//! a manifest is stale only when that changes: to `cargo tw`, not to the macros.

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
/// own, and whether the fixture's manifest is stale there (for `cargo tw`:
/// the macros don't look at a legacy stylesheet).
fn stale_after(name: &str, edit: impl Fn(String) -> String) -> bool {
    let dir = std::env::temp_dir().join(format!("tw-legacy-{}-{name}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let css = std::fs::read_to_string(format!("{FIXTURE}/legacy.css")).unwrap();
    std::fs::write(dir.join("legacy.css"), edit(css)).unwrap();
    let m = manifest();
    let stale = m.stale_inputs(&dir);
    assert_eq!(m.stale_sources(&dir), Vec::<&str>::new());
    std::fs::remove_dir_all(&dir).unwrap();
    assert!(stale.iter().all(|s| *s == "legacy.css"), "{stale:?}");
    !stale.is_empty()
}

#[test]
fn a_legacy_stylesheet_is_tracked_by_what_the_manifest_takes_from_it() {
    let m = manifest();
    assert!(m.legacy.contains_key("legacy.css") && !m.inputs.contains_key("legacy.css"), "{:?}", m.legacy);
    assert!(m.input_paths().any(|p| p == "legacy.css"));
    assert_eq!(m.source_paths().collect::<Vec<_>>(), ["tailwind-typed.json", "tailwind.css"]);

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

/// A legacy stylesheet that the generator couldn't read as PostCSS did is in
/// the manifest by its bytes: every edit to it makes the manifest stale, and
/// still to `cargo tw` alone.
#[test]
fn a_legacy_stylesheet_can_be_hashed_by_its_bytes() {
    let dir = std::env::temp_dir().join(format!("tw-legacy-{}-bytes", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let css = std::fs::read_to_string(format!("{FIXTURE}/legacy.css")).unwrap();
    std::fs::write(dir.join("legacy.css"), &css).unwrap();
    let fixture = std::fs::read_to_string(format!("{FIXTURE}/tw-manifest.json")).unwrap();
    let mut json: serde_json::Value = serde_json::from_str(&fixture).unwrap();
    json["legacy"]["legacy.css"] = format!("bytes:{}", tailwind_typed_core::content_hash(css.as_bytes())).into();
    let m = Manifest::from_json(&json.to_string()).unwrap();
    assert_eq!(m.stale_inputs(&dir), Vec::<&str>::new());

    // An edit that the manifest takes nothing from.
    std::fs::write(dir.join("legacy.css"), format!("{css}/* built */\n")).unwrap();
    assert_eq!(m.stale_inputs(&dir), ["legacy.css"]);
    assert_eq!(m.stale_sources(&dir), Vec::<&str>::new());
    assert!(m.source_paths().all(|p| p != "legacy.css"));
    std::fs::remove_dir_all(&dir).unwrap();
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
/// stylesheet is an input), and so are the one before `modifiers` and the one
/// before compound variants below one another; one of a later format is refused.
#[test]
fn the_previous_manifest_formats_are_read() {
    let json = std::fs::read_to_string(format!("{FIXTURE}/tw-manifest.json")).unwrap();
    assert!(json.contains("\"version\": 6,"));
    for earlier in [3, 4, 5] {
        let earlier = json.replacen("\"version\": 6,", &format!("\"version\": {earlier},"), 1);
        assert!(Manifest::from_json(&earlier).is_ok());
    }
    for other in [2, 7] {
        let error = Manifest::from_json(&json.replacen("\"version\": 6,", &format!("\"version\": {other},"), 1));
        assert!(error.is_err_and(|e| e.contains(&format!("format version {other}"))));
    }
}
