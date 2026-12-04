//! Checker behaviour against tests/fixture/tw-manifest.json (Tailwind 4.1.5
//! default theme + a legacy CSS file reproducing bugs found while migrating a real app).
//! Regenerate the fixture: node crates/cargo-tw/generator/tw-manifest.mjs crates/tailwind-typed-core/tests/fixture/tailwind-typed.json

use std::sync::OnceLock;
use tailwind_typed_core::{check, Manifest};

fn manifest() -> &'static Manifest {
    static M: OnceLock<Manifest> = OnceLock::new();
    M.get_or_init(|| {
        let json = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixture/tw-manifest.json"))
            .expect("fixture manifest");
        Manifest::from_json(&json).unwrap()
    })
}

#[track_caller]
fn accepts(input: &str) {
    let d = check(manifest(), input);
    assert!(d.is_empty(), "expected `{input}` to be accepted, got: {d:#?}");
}

/// Asserts exactly one diagnostic, on `class`, whose message contains `fragment`.
#[track_caller]
fn rejects(input: &str, class: &str, fragment: &str) {
    let d = check(manifest(), input);
    assert_eq!(d.len(), 1, "expected one diagnostic for `{input}`, got: {d:#?}");
    let on = &input[d[0].start..d[0].end];
    assert!(class.contains(on) && !on.is_empty(), "diagnostic on `{on}`, expected within `{class}`: {d:#?}");
    assert!(d[0].message.contains(fragment), "message for `{input}` lacks `{fragment}`: {}", d[0].message);
}

/// Each class on its own (several of them set the same property).
#[track_caller]
fn accepts_each(input: &str) {
    for class in input.split_whitespace() {
        accepts(class);
    }
}

#[test]
fn accepts_valid_classes() {
    accepts("flex items-center gap-2 p-4 px-(--space-200) text-sm text-red-500 bg-white");
    accepts("inline-flex size-[1.5rem] p-(--space-100) font-(--font-weight-medium) max-w-[30rem]");
    // bare values getClassList() doesn't list
    accepts_each("p-13 p-13.25 w-7/9 opacity-37 z-13 grid-cols-13 -mt-13 basis-1/2 aspect-16/9");
    // modifiers
    accepts_each("bg-red-500/37 bg-red-500/[0.3] bg-red-500/(--inline-alpha) text-sm/6 text-sm/tight");
    // arbitrary values and vars
    accepts_each("w-[10px] bg-[url(/a.png)] text-[1.5rem] grid-cols-[1fr_2fr] font-[500] font-[Inter] border-[3px]");
    accepts_each("mt-[-2px] -mt-[2px] -mt-(--space-100) bg-(--success-200) text-(length:--space-200)");
    // arbitrary properties, important
    accepts("[mask-type:luminance] [--inline-progress:40%] w-(--inline-progress) p-2! !m-2");
    // variants
    accepts_each("md:flex max-md:hidden [&:hover]:underline group-[.is-open]:block group-focus/item:flex");
    accepts_each("data-[open]:flex data-open:block aria-expanded:block nth-3:p-2 not-focus:p-2 @md:p-2 @min-md:p-3");
    accepts_each("supports-[display:grid]:grid in-data-open:flex *:p-1 dark:bg-black peer-checked:flex");
    accepts("animate-marquee");
    // same property, different contexts: not a conflict
    accepts("p-2 md:p-4 focus:p-6 p-8!");
    // overlapping but different property sets: Tailwind orders these deterministically
    accepts("p-2 px-4 text-sm leading-5");
}

#[test]
fn rejects_unknown_utilities() {
    rejects("flex font-medum", "font-medum", "did you mean `font-medium`");
    rejects("bg-primary", "bg-primary", "unknown utility");
    rejects("p-13.3", "p-13.3", "bare value `13.3`");
    rejects("bg-13", "bg-13", "bg-");
    rejects("-p-2", "-p-2", "unknown utility");
    rejects("P-4", "P-4", "unknown utility");
}

#[test]
fn rejects_unknown_variants() {
    rejects("hovr:flex", "hovr", "unknown variant `hovr:`");
    rejects("group-md:flex", "group-md", "unknown variant");
    rejects("focus-within/x:flex", "focus-within/x", "unknown variant");
}

#[test]
fn bug1_font_medium_legacy_letter_spacing() {
    rejects("inline-flex font-medium", "font-medium", "letter-spacing: var(--letter-spacing-1)");
    // A variant changes the class name, so the legacy rule no longer matches.
    accepts("md:font-medium");
}

#[test]
fn bug2_whitespace_normal_legacy_counter() {
    // Legacy `.whitespace-normal` only sets an unread var; Tailwind would add white-space to those elements.
    rejects("whitespace-normal", "whitespace-normal", "gets `white-space: normal`");
}

#[test]
fn legacy_compound_selectors() {
    // `.flexcontainer.justify-center` already sets justify-content: harmless
    accepts("justify-center");
    // `.flexself.justify-start` sets justify-self; Tailwind would add justify-content
    rejects("justify-start", "justify-start", "`.flexself.justify-start` (gets `justify-content: flex-start`; matters only where that element is a flex/grid container)");
    // `:not(.bg-transparent)` matches elements *without* the class
    accepts("bg-transparent");
}

#[test]
fn emission_hazards_already_present_are_not_use_site_errors() {
    // tests/fixture/scan/legacy_component.rs spells `whitespace-nowrap` in plain rsx,
    // so Tailwind already emits it: repo-level report, not a tw! error.
    accepts("whitespace-nowrap");
    assert!(manifest().emission.contains_key("whitespace-nowrap"));
    // `whitespace-pre` appears there only inside tw_fmt!: a use would be the first emission.
    rejects("whitespace-pre", "whitespace-pre", "this use would be the first");
}

#[test]
fn bug3_h1_legacy_size_scale() {
    rejects("h-1", "h-1", "calc(0.64 * var(--size))");
    // Equal after resolving tokens: legacy .p-2 = calc(2 * 0.25rem) = Tailwind's.
    accepts("p-2 flex");
}

#[test]
fn bug4_hex_that_is_a_token() {
    rejects("bg-[#caedd5]", "bg-[#caedd5]", "`bg-(--success-200)`");
    rejects("text-[#CAEDD5]/50", "text-[#CAEDD5]/50", "`text-(--success-200)/50`");
    // A theme color gets its utility suggested instead of the variable.
    rejects("bg-[#fff]", "bg-[#fff]", "`bg-white`");
    accepts("bg-[#123456]");
}

#[test]
fn rejects_conflicts_in_one_literal() {
    rejects("p-2 p-4", "p-4", "conflicts with `p-2`");
    rejects("flex hidden", "hidden", "`display`");
    rejects("md:flex md:hidden", "md:hidden", "conflicts");
    rejects("w-[10px] w-4", "w-4", "conflicts with `w-[10px]`");
    rejects("p-2 p-2", "p-2", "duplicate");
    rejects("p-13 p-13.25", "p-13.25", "conflicts with `p-13`");
}

#[test]
fn rejects_undefined_variables() {
    rejects("p-(--space-10)", "--space-10", "undefined CSS variable `--space-10`");
    rejects("p-(--spcae-100)", "--spcae-100", "did you mean `--space-100`");
    rejects("w-[calc(var(--nope)*2)]", "--nope", "undefined");
    // no near name: it may be a variable that CSS never sets
    rejects("[zoom:var(--print-zoom)]", "--print-zoom", "list it in \"extra_vars\"");
    // defined on some element only: still defined
    accepts("h-(--size)");
}

#[test]
fn rejects_variable_of_the_wrong_type() {
    // bg-(--x) is background-color; --space-200 is a length
    rejects("bg-(--space-200)", "bg-(--space-200)", "`background-color`");
    // text-(--x) is color; through a var() chain, --text-brand is a color: fine
    accepts("text-(--text-brand)");
    rejects("text-(--space-200)", "text-(--space-200)", "text-(length:--space-200)");
}

#[test]
fn applies_project_bans() {
    rejects("hover:underline", "hover", "banned");
    rejects("group-hover:underline", "group-hover", "banned");
    rejects("font-bold", "font-bold", "no bold");
}

#[test]
fn diagnostics_point_at_the_class() {
    let input = "flex   font-medum p-2";
    let d = check(manifest(), input);
    assert_eq!(&input[d[0].start..d[0].end], "font-medum");
}

#[test]
fn group_and_peer_markers() {
    accepts("group flex group-focus:p-2");
    accepts("group/item peer peer/email");
    // markers set nothing, so they never conflict
    accepts("group peer");
    rejects("group/", "group/", "plain word");
    rejects("md:group", "group", "unknown utility");
}

#[test]
fn legacy_classes_when_allowed() {
    let mut m = Manifest::from_json(
        &std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixture/tw-manifest.json")).unwrap(),
    )
    .unwrap();
    assert!(!check(&m, "card flex").is_empty());
    m.legacy_classes = ["card".into(), "progress".into()].into();
    assert!(check(&m, "card progress flex").is_empty());
    // a variant or `!` would need a Tailwind rule
    assert!(!check(&m, "md:card").is_empty());
}

/// The generator's input hashes match the macro's (same function, CRLF-insensitive),
/// so a fresh manifest is never reported stale.
#[test]
fn fixture_inputs_are_not_stale() {
    let dir = std::path::Path::new(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixture"));
    assert!(manifest().inputs.contains_key("tailwind.css"), "{:?}", manifest().inputs);
    assert_eq!(manifest().stale_inputs(dir), Vec::<&str>::new());
}

/// Only the config fields the manifest is derived from make it stale.
#[test]
fn config_staleness_is_per_field() {
    let dir = std::env::temp_dir().join(format!("tw-config-stale-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let m = manifest();
    let config = m.config.as_ref().expect("the fixture records its config");
    let mut fields = config.fields.clone();
    fields.retain(|_, v| !v.is_null());
    let write = |extra: &[(&str, serde_json::Value)]| {
        let mut f = fields.clone();
        f.extend(extra.iter().map(|(k, v)| (k.to_string(), v.clone())));
        std::fs::write(dir.join(&config.path), serde_json::Value::Object(f).to_string()).unwrap();
    };
    write(&[]);
    assert_eq!(m.stale_inputs(&dir), Vec::<&str>::new());
    write(&[("lint", true.into()), ("inline", "x.txt".into())]);
    assert_eq!(m.stale_inputs(&dir), Vec::<&str>::new());
    write(&[("legacy", serde_json::json!(["other.css"]))]);
    assert_eq!(m.stale_inputs(&dir), [config.path.as_str()]);
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn content_hash_ignores_line_endings() {
    use tailwind_typed_core::content_hash;
    assert_eq!(content_hash(b"a\r\nb\n"), content_hash(b"a\nb\n"));
    assert_ne!(content_hash(b"a\nb\n"), content_hash(b"a\nc\n"));
    // FNV-1a 32 test vector
    assert_eq!(content_hash(b"a"), "e40c292c");
}

/// A crate that several apps compile is checked against each app's manifest.
#[test]
fn a_class_list_must_pass_in_every_project() {
    use tailwind_typed_core::check_classes_in;
    // Another app: without the marquee animation, and with a legacy `.grid`.
    let json = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixture/tw-manifest.json")).unwrap();
    let mut other: serde_json::Value = serde_json::from_str(&json).unwrap();
    other["classes"].as_object_mut().unwrap().remove("animate-marquee").expect("the fixture's theme has it");
    other["collisions"]["grid"] = "legacy `.grid` also sets `gap: 1rem`".into();
    let other = Manifest::from_json(&other.to_string()).unwrap();
    let both = [("apps/shop/tailwind-typed.json", manifest()), ("apps/admin/tailwind-typed.json", &other)];
    let messages = |input: &str| -> Vec<String> {
        check_classes_in(&both, input).diagnostics.into_iter().map(|d| d.message).collect()
    };

    assert!(messages("flex p-4").is_empty());
    // The keys are the first project's: the same as with it alone.
    assert_eq!(check_classes_in(&both, "flex p-4").keys.len(), 2);
    // A problem every project has is reported as it is, once.
    assert_eq!(
        messages("flex flexx"),
        check(manifest(), "flex flexx").into_iter().map(|d| d.message).collect::<Vec<_>>()
    );
    // A problem only some have names them, in source order.
    let found = messages("grid p-4 animate-marquee flexx");
    assert_eq!(found.len(), 3, "{found:#?}");
    assert!(
        found[0].contains("`grid` collides")
            && found[0].ends_with("(in the project of apps/admin/tailwind-typed.json)")
    );
    assert!(
        found[1].contains("animate-marquee")
            && found[1].ends_with("(in the project of apps/admin/tailwind-typed.json)")
    );
    assert!(found[2].contains("flexx") && !found[2].contains("in the project of"), "{}", found[2]);
    // One project alone is `check_classes`.
    assert_eq!(check_classes_in(&both[1..], "animate-marquee").diagnostics, check(&other, "animate-marquee"));
}
