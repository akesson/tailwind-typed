//! The checker's approximations vs what Tailwind really does.
//!
//! By default against the checked-in 4.1.5 fixture; CI also runs it for other
//! Tailwind versions with `TW_EXACT_MANIFEST` and `TW_EXACT_JSON` pointing at a
//! manifest and `--resolve` output generated with that version.
//!
//! tests/fixture/exact.json is real Tailwind's answer for every utility in
//! tests/fixture/corpus.txt (the class strings of a real Dioxus app with custom properties, colors and
//! component class names anonymized or removed, plus
//! every functional root × a spread of value shapes), for every variant form
//! in tests/fixture/variants.txt (each variant with a spread of what can follow
//! it, and each compound variant below each compound variant with every
//! variant after it) and for every class in tests/fixture/edge.txt
//! (written by hand: the shapes a generated corpus has none of). Regenerate with:
//!   node crates/cargo-tw/generator/tw-manifest.mjs crates/tailwind-typed-core/tests/fixture/tailwind-typed.json \
//!     --resolve < <(cat crates/tailwind-typed-core/tests/fixture/{corpus,variants,edge}.txt) > crates/tailwind-typed-core/tests/fixture/exact.json

use std::collections::BTreeMap;
use tailwind_typed_core::{check, resolve, Manifest, Props};

const DIR: &str = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixture");

/// The manifest and real Tailwind's answers to compare.
fn fixture() -> (Manifest, BTreeMap<String, Option<Vec<String>>>) {
    let path = |var: &str, file: &str| std::env::var(var).unwrap_or_else(|_| format!("{DIR}/{file}"));
    let m =
        Manifest::from_json(&std::fs::read_to_string(path("TW_EXACT_MANIFEST", "tw-manifest.json")).unwrap()).unwrap();
    let exact = serde_json::from_str(&std::fs::read_to_string(path("TW_EXACT_JSON", "exact.json")).unwrap()).unwrap();
    (m, exact)
}

#[test]
fn approximations_match_tailwind() {
    let (m, exact) = fixture();

    let corpus = std::fs::read_to_string(format!("{DIR}/corpus.txt")).unwrap();
    let (mut false_reject, mut false_accept, mut wrong_props, mut unknown) = (vec![], vec![], vec![], 0);
    for (class, truth) in corpus.lines().map(|c| (c, &exact[c])) {
        match (resolve(&m, class), truth) {
            (Ok(Props::Known(p)), Some(t)) if &p != t => wrong_props.push(format!("{class}: {p:?} vs tailwind {t:?}")),
            (Ok(Props::Unknown), Some(_)) => unknown += 1,
            (Ok(_), None) => false_accept.push(class.to_string()),
            (Err(e), Some(_)) => false_reject.push(format!("{class}: {e}")),
            _ => {}
        }
    }
    let total = corpus.lines().count();
    eprintln!(
        "{total} classes: {} false rejects, {} false accepts, {} wrong property sets, {unknown} accepted with unknown properties",
        false_reject.len(),
        false_accept.len(),
        wrong_props.len()
    );
    let show = |v: &[String]| v.iter().take(40).cloned().collect::<Vec<_>>().join("\n  ");
    assert!(
        false_reject.is_empty() && false_accept.is_empty() && wrong_props.is_empty(),
        "\nfalse rejects:\n  {}\nfalse accepts:\n  {}\nwrong props:\n  {}",
        show(&false_reject),
        show(&false_accept),
        show(&wrong_props)
    );
}

/// Every variant form in tests/fixture/variants.txt (as `variant:flex`),
/// accepted or rejected exactly as Tailwind does.
#[test]
fn variants_match_tailwind() {
    let (m, exact) = fixture();
    let variants = std::fs::read_to_string(format!("{DIR}/variants.txt")).unwrap();
    let mut wrong = vec![];
    for class in variants.lines() {
        // The fixture bans `hover`; a ban is a deliberate rejection, not a disagreement.
        let ours = check(&m, class).iter().all(|d| d.message.contains("banned"));
        let tailwind = exact[class].is_some();
        if ours != tailwind {
            wrong.push(format!("{class}: tailwind {}, tw! {}", accepted(tailwind), accepted(ours)));
        }
    }
    eprintln!("{} variant forms, {} disagreements", variants.lines().count(), wrong.len());
    assert!(wrong.is_empty(), "\n  {}", wrong.join("\n  "));
}

/// The classes in tests/fixture/edge.txt, whole (variants and `!` included):
/// arbitrary values that are empty, unbalanced or have stray punctuation,
/// numbers at the edges of what a utility takes, names with nothing after
/// them. Accepted or rejected exactly as Tailwind does, and where it is a
/// utility alone, with the properties Tailwind sets.
///
/// A class goes in here when the checker and every tested Tailwind agree on
/// it. One they disagree on is a bug in the checker: fix it, then add the class.
#[test]
fn edge_cases_match_tailwind() {
    let (m, exact) = fixture();
    let edge = std::fs::read_to_string(format!("{DIR}/edge.txt")).unwrap();
    let mut wrong = vec![];
    for class in edge.lines() {
        let truth = exact.get(class).unwrap_or_else(|| panic!("exact.json has no `{class}`: regenerate it"));
        let ours = check(&m, class).is_empty();
        if ours != truth.is_some() {
            wrong.push(format!("{class}: tailwind {}, tw! {}", accepted(truth.is_some()), accepted(ours)));
            continue;
        }
        // A utility alone (`resolve` knows no variants and no `!`).
        if let (Some(t), Ok(Props::Known(p))) = (truth, resolve(&m, class)) {
            if &p != t {
                wrong.push(format!("{class}: sets {p:?}, tailwind {t:?}"));
            }
        }
    }
    eprintln!("{} edge cases, {} disagreements", edge.lines().count(), wrong.len());
    assert!(wrong.is_empty(), "\n  {}", wrong.join("\n  "));
}

fn accepted(b: bool) -> &'static str {
    if b {
        "accepts"
    } else {
        "rejects"
    }
}
