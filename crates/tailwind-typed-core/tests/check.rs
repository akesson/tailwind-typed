//! Checker behaviour against tests/fixture/tw-manifest.json (Tailwind 4.1.5
//! default theme + a legacy CSS file reproducing bugs found while migrating a real app).
//! Regenerate the fixture: cargo run -p cargo-tw -- tw manifest --config crates/tailwind-typed-core/tests/fixture/tailwind-typed.json

use std::sync::OnceLock;
use tailwind_typed_core::{check, Manifest};

fn manifest() -> &'static Manifest {
    static M: OnceLock<Manifest> = OnceLock::new();
    M.get_or_init(fresh)
}

/// A copy of the fixture manifest to change.
fn fresh() -> Manifest {
    let json = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixture/tw-manifest.json"))
        .expect("fixture manifest");
    Manifest::from_json(&json).unwrap()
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
    accepts("inline-flex size-[1.3rem] p-(--space-100) font-(--font-weight-medium) max-w-[30.1rem]");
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

/// A suggestion is a name that the word is a typo of: one with nothing of the
/// word in it is none.
#[test]
fn a_suggestion_has_something_of_the_word() {
    let message = |input: &str| check(manifest(), input).remove(0).message;
    assert_eq!(message("hovr:p-2"), "unknown variant `hovr:`; did you mean `hover:`?");
    assert_eq!(message("xy:p-2"), "unknown variant `xy:`; did you mean `xl:`?");
    // One character is as far from `*` as from anything.
    assert_eq!(message("q:p-2"), "unknown variant `q:`");
    assert_eq!(message("é:p-2"), "unknown variant `é:`");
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
fn arbitrary_value_that_a_named_class_sets() {
    // A theme token of the same root (`--tracking-1: 0.0125rem`, `--text-5: 0.8888rem`).
    rejects("tracking-[0.0125rem]", "tracking-[0.0125rem]", "is `tracking-1`; write that");
    // `--spacing-18: 4.75rem`: `h-18` is that, not 18 × 0.25rem.
    rejects("h-[4.75rem]", "h-[4.75rem]", "is `h-19` or `h-18`");
    accepts("h-[4.5rem]");
    rejects("md:text-[0.8888rem]", "text-[0.8888rem]", "is `text-5`");
    rejects("leading-[1.5]", "leading-[1.5]", "is `leading-normal`");
    // A multiple of the spacing (1rem = 4 × 0.25rem), also as Tailwind doesn't list it.
    rejects("h-[1rem]", "h-[1rem]", "is `h-4`");
    rejects("w-[3.3125rem]", "w-[3.3125rem]", "is `w-13.25`");
    rejects("h-[1px]", "h-[1px]", "is `h-px`");
    // Two names for the value: both.
    rejects("w-[16rem]", "w-[16rem]", "is `w-64` or `w-3xs`");
    // The modifier goes with it.
    rejects("text-[0.8888rem]/6", "text-[0.8888rem]/6", "is `text-5/6`");
    // Only by rounding, either way.
    rejects(
        "tracking-[0.013rem]",
        "tracking-[0.013rem]",
        "differs from `tracking-1` (`0.0125rem`) only by rounding; write `tracking-1`",
    );
    rejects("text-[0.889rem]", "text-[0.889rem]", "`text-5` (`0.8888rem`)");
    rejects("text-[0.88875rem]", "text-[0.88875rem]", "`text-5` (`0.8888rem`)");
    accepts_each("text-[0.89rem] tracking-[0.014rem] h-[1.1rem] w-[3.3rem] h-[1.0001rem]");
    // No px↔rem: `0.2px` is not `0.0125rem` where the root font size isn't 16px.
    accepts_each("tracking-[0.2px] h-[16px] text-[14.2208px]");
    // `text-sm` also sets `line-height`, so `text-[0.875rem]` is not it.
    accepts("text-[0.875rem]");
    // A token with another value under `.dark` has no one value.
    accepts("rounded-[0.3rem]");
    // `font-medium` collides with a legacy class, `font-bold` is banned: not suggested.
    accepts_each("font-[500] font-[700]");
    rejects("font-[300]", "font-[300]", "is `font-light`");
    // `h-1` collides too (the legacy CSS has another size scale).
    accepts("h-[0.25rem]");
    // Not a quantity, or of another root.
    accepts_each("text-[length:0.8888rem] -mt-[1rem] mt-[-1rem] w-[50%] tracking-[var(--tracking-1)]");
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

/// Classes are text: any character can be in an arbitrary value.
#[test]
fn accepts_classes_that_are_not_ascii() {
    accepts_each(
        "content-['✓'] before:content-['•'] content-['é_à'] font-['Ünïcode'] [--inline-label:'é'] w-[calc(1px+2px)]",
    );
    rejects("p-2 é", "é", "unknown utility `é`");
    rejects("é:flex", "é", "unknown variant `é:`");
}

/// Whatever is in the literal, the check answers: a panic would be the
/// macro's, with no word about the class. Strings of the pieces classes are
/// made of, in every order, with characters of one to four bytes among them.
#[test]
fn never_panics() {
    const PIECES: &[&str] = &[
        "p",
        "w",
        "bg",
        "text",
        "content",
        "group",
        "peer",
        "data",
        "supports",
        "not",
        "has",
        "min",
        "nth",
        "@",
        "md",
        "hover",
        "red",
        "500",
        "sm",
        "13",
        "1",
        "0",
        "2",
        ".",
        "5",
        "%",
        "px",
        "rem",
        "calc",
        "var",
        "url",
        "theme",
        "--",
        "--space-100",
        "--x",
        "-",
        "_",
        "/",
        ":",
        "!",
        "*",
        "#",
        "&",
        "=",
        ",",
        ";",
        "'",
        "\"",
        "\\",
        "[",
        "]",
        "(",
        ")",
        "{",
        "}",
        " ",
        "\t",
        "\n",
        "é",
        "→",
        "✓",
        "😀",
        "length",
        "color",
    ];
    // With few classes to suggest for an unknown one (the search among all of
    // them takes most of a check's time): the rest of the manifest is the fixture's.
    let json = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixture/tw-manifest.json")).unwrap();
    let mut small: serde_json::Value = serde_json::from_str(&json).unwrap();
    let classes = small["classes"].as_object_mut().unwrap();
    let keep: Vec<String> = classes.keys().step_by(200).cloned().collect();
    classes.retain(|class, _| keep.contains(class));
    let small = Manifest::from_json(&small.to_string()).unwrap();
    // xorshift: the same strings in every run.
    let mut seed = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = move |below: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % below as u64) as usize
    };
    for _ in 0..40_000 {
        let input: String = (0..1 + next(12)).map(|_| PIECES[next(PIECES.len())]).collect();
        let checked = std::panic::catch_unwind(|| tailwind_typed_core::check_classes(&small, &input));
        let checked = checked.unwrap_or_else(|_| panic!("the check panics on {input:?}"));
        // A diagnostic is of a part of the input that can be shown.
        for d in &checked.diagnostics {
            assert!(input.get(d.start..d.end).is_some(), "{input:?}: no {}..{} ({})", d.start, d.end, d.message);
        }
    }
}

/// An arbitrary value, modifier or variant with nothing in it (`_` is a
/// space): Tailwind generates nothing for the class.
#[test]
fn rejects_arbitrary_values_that_are_empty() {
    rejects("w-[]", "w-[]", "`w-[]`: an arbitrary value can't be empty");
    rejects("flex w-[_]", "w-[_]", "an arbitrary value can't be empty");
    rejects("-mt-[__]", "-mt-[__]", "`-mt-[__]`: an arbitrary value can't be empty");
    rejects("w-[length:]", "w-[length:]", "an arbitrary value can't be empty");
    rejects("bg-red-500/[]", "bg-red-500/[]", "does not accept the modifier `/[]`");
    rejects("[]:flex", "[]", "malformed arbitrary variant `[]:`");
    rejects("[_]:flex", "[_]", "malformed arbitrary variant `[_]:`");
    rejects("data-[]:flex", "data-[]", "unknown variant `data-[]:`");
    rejects("group-[_]:flex", "group-[_]", "unknown variant");
    rejects("peer-[]/email:flex", "peer-[]/email", "unknown variant");
    // An escaped underscore is one.
    accepts_each(r"w-[\_] content-['_'] [&_p]:flex data-[x]:flex");
}

#[test]
fn rejects_what_is_in_parentheses_but_not_a_variable() {
    rejects("bg-(nope)", "bg-(nope)", "`(nope)` must be a CSS variable, like `bg-(--my-var)`");
    rejects("p-(space-100)", "p-(space-100)", "must be a CSS variable, like `p-(--my-var)`");
    // A hint that is no type: Tailwind takes the variable as it does without one.
    accepts_each("w-(foo:--space-100) font-(foo:--space-100)");
    // A root that takes no value of its own kind is not that root.
    rejects("max-w-screen-(--space-100)", "max-w-screen-(--space-100)", "unknown utility");
    rejects("max-w-screen-[10px]", "max-w-screen-[10px]", "unknown utility");
}

/// What a root takes is the manifest's to say: in Tailwind 4.1.5 nearly every
/// root takes any arbitrary value, so here is `w-` as a root that doesn't.
#[test]
fn a_root_says_which_arbitrary_values_it_takes() {
    let json = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixture/tw-manifest.json")).unwrap();
    let mut m: serde_json::Value = serde_json::from_str(&json).unwrap();
    // The samples that are colors: a value is taken like the first sample of its kind.
    let colors: Vec<usize> = (0..m["arb_samples"].as_array().unwrap().len())
        .filter(|&i| ["#caedd5", "rgb(1_2_3)", "red", "transparent"].contains(&m["arb_samples"][i].as_str().unwrap()))
        .collect();
    assert_eq!(colors.len(), 4, "the color samples of the fixture");
    let w = &mut m["functional"]["w"];
    for i in colors {
        w["arb"][i] = serde_json::Value::Null;
    }
    w["arb_typed"].as_object_mut().unwrap().remove("color").expect("`w-[color:…]` in the fixture");
    w["var_typed"].as_object_mut().unwrap().remove("color").expect("`w-(color:…)` in the fixture");
    let m = Manifest::from_json(&m.to_string()).unwrap();
    let message = |class: &str| match &check(&m, class)[..] {
        [d] => d.message.clone(),
        other => panic!("{class}: {other:#?}"),
    };
    assert_eq!(message("w-[blue]"), "`w-[blue]`: Tailwind 4.1.5 generates nothing for this `w-` value");
    assert_eq!(message("w-[color:blue]"), "`w-` does not accept a `color` value");
    assert_eq!(message("w-(color:--success-200)"), "`w-` does not accept a `color` variable");
    // The values it still takes, and a hint that is no data type (the value is as written).
    for class in ["w-[10px]", "w-[length:10px]", "w-(length:--space-100)", "w-[foo:10px]"] {
        assert_eq!(check(&m, class), [], "{class}");
    }
    // A value like none of the samples can't be told: accepted, and it conflicts with nothing.
    use tailwind_typed_core::{resolve, Props};
    assert_eq!(check(&m, "w-[10%_20%] w-4"), []);
    assert_eq!(resolve(&m, "w-[10%_20%]"), Ok(Props::Unknown));
    assert_eq!(resolve(&m, "-mt-[10%_20%]"), Ok(Props::Unknown));
}

/// A modifier is that of what the class sets: a line height for a font size,
/// an opacity for a color.
#[test]
fn a_modifier_goes_with_what_the_class_sets() {
    accepts_each("text-sm/6 text-sm/none text-sm/tight text-[10px]/6 text-red-500/50 text-red-500/37.5");
    rejects("text-red-500/tight", "text-red-500/tight", "`text-red-500` does not accept the modifier `/tight`");
    rejects("text-sm/6.3", "text-sm/6.3", "`text-sm` does not accept the modifier `/6.3`");
    // A number as Tailwind writes one, a multiple of 0.25.
    rejects("bg-red-500/050", "bg-red-500/050", "does not accept the modifier `/050`");
    rejects("bg-red-500/5.55", "bg-red-500/5.55", "does not accept the modifier `/5.55`");
    // Any word: a color space, a container's name.
    accepts_each("bg-linear-to-r/oklch bg-linear-45/oklch bg-conic/oklch bg-radial/[in_oklch] @container/sidebar");
    rejects("bg-linear-[45deg]/oklch", "bg-linear-[45deg]/oklch", "`bg-linear-[45deg]` does not take a modifier");
    rejects("shadow-inherit/50", "shadow-inherit/50", "`shadow-inherit` does not take a modifier (`/50`)");
    // The root on its own takes one where Tailwind says so.
    accepts_each("shadow/50 drop-shadow/50");
    rejects("rounded/50", "rounded/50", "`rounded` does not take a modifier (`/50`)");
    // A value with a type hint takes one if what it then sets does.
    accepts_each("bg-[color:red]/50 stroke-(color:--success-200)/50");
    rejects("bg-[length:10px]/50", "bg-[length:10px]/50", "`bg-[length:10px]` does not take a modifier");
    rejects("stroke-(length:--space-100)/50", "stroke-(length:--space-100)/50", "does not take a modifier");
    // An arbitrary property's is an opacity.
    accepts_each("[color:red]/50 [color:red]/[0.3] [--my_var:1]/50 [grid-area:1/2/3/4]");
    rejects("[color:red]/foo", "[color:red]/foo", "`[color:red]` does not accept the modifier `/foo`");

    // What it sets with the modifier is what conflicts.
    rejects("text-[10px]/6 text-sm", "text-sm", "both set `font-size`, `line-height`");
    accepts("text-[10px] leading-4");
    accepts("shadow-red-500/50 shadow-md/50");
    rejects("shadow-md/50 shadow-lg/20", "shadow-lg/20", "`--tw-shadow-alpha`");
}

/// Values and names that Tailwind's class list has none of.
#[test]
fn accepts_what_tailwind_does_not_list() {
    accepts_each("from-13% via-0% to-100% mask-x-from-13% font-stretch-73% max-w-screen-sm filter-none");
    rejects("from-13.5%", "from-13.5%", "unknown utility");
    rejects("from-007%", "from-007%", "unknown utility");
    rejects("font-stretch-13%", "font-stretch-13%", "unknown utility");
    rejects("w-7/09", "w-7/09", "`w-7` does not accept the modifier `/09`");
    // A type that only a hint names.
    accepts("bg-[size:10px] bg-red-500");
    rejects("bg-[size:10px] bg-cover", "bg-cover", "both set `background-size`");
}

/// Tailwind takes `[property:value]` for any property that starts with a
/// lowercase letter or `-`.
#[test]
fn arbitrary_property_names() {
    accepts_each("[--my_var:1] [-webkit-line-clamp:2] [--:1] [color:_]");
    rejects("[Color:red]", "[Color:red]", "invalid arbitrary property `[Color:red]`");
    rejects("[color:]", "[color:]", "invalid arbitrary property");
    rejects("[color]", "[color]", "needs the form `[property:value]`");
}

/// A `;` or a `}` would end the declaration, and a bracket that isn't paired
/// leaves it open. Tailwind before 4.3 (the fixture's too) lets the unpaired
/// `(` through, into CSS that no browser reads: refused whatever the version.
#[test]
fn rejects_arbitrary_values_that_are_not_well_formed() {
    let unpaired = "an arbitrary value can't have a `;`, a `}` or a bracket that isn't paired";
    for class in ["w-[a;b]", "w-[a}b]", "w-[a)b]", "w-[calc(1px]", "w-[calc(1px))]", "w-[(a]]", "-mt-[(]"] {
        rejects(class, class, unpaired);
    }
    rejects("[color:red;top:0]", "[color:red;top:0]", "invalid arbitrary property");
    rejects("[color:calc(1px]", "[color:calc(1px]", "invalid arbitrary property");
    rejects("bg-red-500/[(a]", "bg-red-500/[(a]", "does not accept the modifier `/[(a]`");
    rejects("[&{a}]:flex", "[&{a}]", "malformed arbitrary variant");
    rejects("[&a)b]:flex", "[&a)b]", "malformed arbitrary variant");
    // Unpaired, the `(` and the `'` have the `:` after them too: all of it is one utility.
    rejects("[&:nth-child(2]:flex", "[&:nth-child(2]:flex", "unknown utility");
    rejects("[&'a]:flex", "[&'a]:flex", "unknown utility");
    rejects("group-[a;b]:flex", "group-[a;b]", "unknown variant");
    // Inside brackets or a string, and escaped, they are text.
    accepts_each(r"w-[calc((1px+2px)*2)] w-[(a;b)] content-['a;b'] content-[')'] w-[\(a] [color:(a}b)]");
    accepts_each(r"[&:nth-child(2)]:flex [&[data-x='a;b']]:flex supports-[(display:grid)]:flex");

    // A `:` with no type before it: nothing since Tailwind 4.1.18.
    rejects("w-[:10px]", "w-[:10px]", "`w-[:10px]`: there is no type before the `:`");
    rejects("bg-(:--success-200)", "bg-(:--success-200)", "`bg-(:--success-200)`: there is no type before the `:`");
}

/// A manifest of the format before `modifiers` has one `modifier` for a root:
/// its classes are checked as the release that generated it did.
#[test]
fn the_modifiers_of_an_earlier_manifest() {
    let json = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixture/tw-manifest.json")).unwrap();
    let mut m: serde_json::Value = serde_json::from_str(&json).unwrap();
    m["version"] = 4.into();
    m.as_object_mut().unwrap().remove("property_modifier").expect("`property_modifier` in the fixture");
    let shadow = m["functional"]["shadow"].as_object_mut().unwrap();
    shadow.remove("modifiers").expect("`modifiers` in the fixture");
    shadow.insert(
        "modifier".into(),
        serde_json::json!({ "int": true, "decimal": true, "arb": true, "var": true, "named": [], "adds": ["--tw-shadow-alpha"] }),
    );
    let m = Manifest::from_json(&m.to_string()).unwrap();
    let message = |class: &str| match &check(&m, class)[..] {
        [d] => d.message.clone(),
        other => panic!("{class}: {other:#?}"),
    };
    for class in ["shadow-md/50", "shadow-md/37.5", "shadow-md/[0.3]", "shadow-red-500/50", "bg-red-500/50"] {
        assert_eq!(check(&m, class), [], "{class}");
    }
    assert_eq!(message("shadow-md/tight"), "`shadow-md` does not accept the modifier `/tight`");
    assert!(message("shadow-md/50 shadow-lg/20").contains("`--tw-shadow-alpha`"));
    assert_eq!(message("[color:red]/50"), "`[color:red]` does not accept the modifier `/50`");
}

/// Since Tailwind 4.2 `aspect-` takes a fraction of multiples of 0.25
/// (`ratio` in the manifest; the fixture's 4.1.5 takes whole numbers).
#[test]
fn a_fraction_of_decimals_where_the_root_takes_one() {
    rejects("aspect-1.5/2", "aspect-1.5/2", "`aspect-` does not accept the bare value `1.5`");
    let json = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixture/tw-manifest.json")).unwrap();
    let mut m: serde_json::Value = serde_json::from_str(&json).unwrap();
    let bare = &mut m["functional"]["aspect"]["bare"];
    bare["ratio"] = bare["fraction"].clone();
    let m = Manifest::from_json(&m.to_string()).unwrap();
    for class in ["aspect-1.5/2", "aspect-16/9.5", "aspect-0/37.5", "aspect-16/9"] {
        assert_eq!(check(&m, class), [], "{class}");
    }
    for class in ["aspect-13.3/2", "aspect-016/9", "aspect-1.50/2", "w-1.5/2"] {
        assert_eq!(check(&m, class).len(), 1, "{class}");
    }
}

/// The fixture's manifest with `change` made to its JSON.
fn manifest_with(change: impl FnOnce(&mut serde_json::Value)) -> Manifest {
    let json = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixture/tw-manifest.json")).unwrap();
    let mut m: serde_json::Value = serde_json::from_str(&json).unwrap();
    change(&mut m);
    Manifest::from_json(&m.to_string()).unwrap()
}

/// Tailwind 4.1.18 and later pass a name after `not-` on to the variant that
/// follows (`forwards_name`); the fixture's 4.1.5 does not.
#[test]
fn a_name_is_passed_on_to_the_variant_that_follows() {
    rejects("not-group-active/item:flex", "not-group-active/item", "unknown variant");
    let m = manifest_with(|m| {
        let not = m["variants"].as_array_mut().unwrap().iter_mut().find(|v| v["name"] == "not").unwrap();
        not["forwards_name"] = true.into();
    });
    for class in ["not-group-active/item:flex", "not-group-not-active/item:flex", "not-group-active:flex"] {
        assert!(check(&m, class).is_empty(), "{class}");
    }
    // Nothing after `not-` that takes the name, or no name.
    for class in ["not-active/item:flex", "not-[.x]/item:flex", "not-data-open/item:flex", "not-group-active/:flex"] {
        assert_eq!(check(&m, class).len(), 1, "{class}");
    }
}

/// What a compound variant doesn't take is no typo, and the message says so.
#[test]
fn a_variant_that_a_compound_variant_does_not_take() {
    let message = |m: &Manifest, class: &str| check(m, class).remove(0).message;
    let m = manifest();
    assert_eq!(
        message(m, "group-md:flex"),
        "unknown variant `group-md:`; `md:` is a variant, but Tailwind generates nothing for it after `group-`"
    );
    assert_eq!(
        message(m, "group-not-hover:flex"),
        "unknown variant `group-not-hover:`; `not-hover:` is a variant, but Tailwind generates nothing for it after `group-`"
    );
    // With a name, the name may be what is wrong; and what follows is no variant.
    assert_eq!(message(m, "group-md/item:flex"), "unknown variant `group-md/item:`");
    assert_eq!(message(m, "group-activ:flex"), "unknown variant `group-activ:`");
    // A manifest of the format before: whatever it rejects below a compound
    // variant, a new one may have.
    let old = manifest_with(|m| m["version"] = 5.into());
    assert_eq!(
        message(&old, "group-not-hover:flex"),
        "unknown variant `group-not-hover:`; tw-manifest.json has format version 5, which may lack a compound \
         variant below another: regenerate it with `cargo tw manifest`"
    );
    assert!(message(&old, "group-md:flex").ends_with("after `group-`"));
}

/// The time to check compound variants below one another is no power of
/// their number (it was, and 40 of them would not end).
#[test]
fn many_compound_variants_below_one_another() {
    accepts(&format!("{}active:flex", "not-".repeat(40)));
    accepts(&format!("{}active:flex", "group-has-not-".repeat(12)));
    let nothing = format!("{}md", "group-not-".repeat(20));
    rejects(&format!("{nothing}:flex"), &nothing, "unknown variant");
}

#[test]
fn the_fix_is_the_class_every_project_names() {
    use tailwind_typed_core::check_classes_in;
    let fix = |other: &Manifest| {
        let d = check_classes_in(&[("a", manifest()), ("b", other)], "flex h-[1rem]").diagnostics;
        d.iter().map(|d| (d.message.clone(), d.fix.clone())).collect::<Vec<_>>()
    };
    let one = |m: &Manifest| check(m, "h-[1rem]")[0].fix.clone();
    assert_eq!(one(manifest()), Some("h-4".into()));
    assert_eq!(check(manifest(), "max-w-[18rem]")[0].fix, None, "two names: the choice is yours");

    // `b` has another error for it too, and names `h-4` as well: written.
    let mut collides = fresh();
    collides.collisions.insert("h-[1rem]".into(), "a legacy rule".into());
    let d = fix(&collides);
    assert!(d.iter().any(|(m, f)| m.contains("is `h-4`") && f.as_deref() == Some("h-4")), "{d:#?}");
    // `h-4` fails in `b`: not written.
    let mut fails = fresh();
    fails.collisions.insert("h-4".into(), "a legacy rule".into());
    let d = fix(&fails);
    assert!(d.iter().any(|(m, _)| m.contains("is `h-4`")) && d.iter().all(|(_, f)| f.is_none()), "{d:#?}");
}
