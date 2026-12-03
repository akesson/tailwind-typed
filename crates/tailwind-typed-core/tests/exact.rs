//! The checker's approximations vs what Tailwind 4.1.5 really does.
//!
//! tests/fixture/exact.json is real Tailwind's answer for every utility in
//! tests/fixture/corpus.txt (the class strings of a real Dioxus app with custom properties, colors and
//! component class names anonymized or removed, plus
//! every functional root × a spread of value shapes). Regenerate with:
//!   node generator/tw-manifest.mjs crates/tailwind-typed-core/tests/fixture/tailwind-typed.json \
//!     --resolve < <(cat crates/tailwind-typed-core/tests/fixture/{corpus,variants}.txt) > crates/tailwind-typed-core/tests/fixture/exact.json

use std::collections::BTreeMap;
use tailwind_typed_core::{resolve, Manifest, Props};

#[test]
fn approximations_match_tailwind() {
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixture");
    let m = Manifest::from_json(&std::fs::read_to_string(format!("{dir}/tw-manifest.json")).unwrap()).unwrap();
    let exact: BTreeMap<String, Option<Vec<String>>> =
        serde_json::from_str(&std::fs::read_to_string(format!("{dir}/exact.json")).unwrap()).unwrap();

    let corpus = std::fs::read_to_string(format!("{dir}/corpus.txt")).unwrap();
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
    let dir = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixture");
    let m = Manifest::from_json(&std::fs::read_to_string(format!("{dir}/tw-manifest.json")).unwrap()).unwrap();
    let exact: BTreeMap<String, Option<Vec<String>>> =
        serde_json::from_str(&std::fs::read_to_string(format!("{dir}/exact.json")).unwrap()).unwrap();
    let variants = std::fs::read_to_string(format!("{dir}/variants.txt")).unwrap();
    let mut wrong = vec![];
    for class in variants.lines() {
        // The fixture bans `hover`; a ban is a deliberate rejection, not a disagreement.
        let ours = tailwind_typed_core::check(&m, class).iter().all(|d| d.message.contains("banned"));
        let tailwind = exact[class].is_some();
        if ours != tailwind {
            wrong.push(format!("{class}: tailwind {}, tw! {}", accepted(tailwind), accepted(ours)));
        }
    }
    eprintln!("{} variant forms, {} disagreements", variants.lines().count(), wrong.len());
    assert!(wrong.is_empty(), "\n  {}", wrong.join("\n  "));
}

fn accepted(b: bool) -> &'static str {
    if b {
        "accepts"
    } else {
        "rejects"
    }
}
