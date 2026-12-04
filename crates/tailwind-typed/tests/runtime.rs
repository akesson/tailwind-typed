//! The debug-build runtime check of `tw_fmt!` parts the compiler can't see.
use tailwind_typed::{tw, tw_fmt, unchecked, Tw, TwString};

fn width(full: bool) -> Tw {
    if full {
        tw!("w-full")
    } else {
        tw!("w-4")
    }
}

#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "`w-4` conflicts with a class in `{width(true)}` (`w-full`)")]
fn literal_vs_runtime_value() {
    let _ = tw_fmt!("w-4 {width(true)}");
}

#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "contain classes that set the same properties")]
fn two_runtime_values() {
    let a = width(true);
    let b = width(false);
    let _ = tw_fmt!("{a} {b}");
}

fn button() -> TwString {
    tw_fmt!("flex items-center {}", tw!("px-2"))
}

fn card() -> Tw {
    tw!("flex rounded")
}

/// The same class in two parts, or in the literal and a part, is no conflict.
#[test]
fn same_class_in_two_parts_is_fine() {
    let a = width(true);
    assert_eq!(tw_fmt!("{a} {}", width(true)), "w-full w-full");
    assert_eq!(tw_fmt!("{button()} {card()}"), "flex items-center px-2 flex rounded");
    assert_eq!(tw_fmt!("flex {card()}"), "flex flex rounded");
    // composed: the keys `button()` keeps include `flex` from its literal
    let composed = tw_fmt!("{button()} gap-2");
    assert_eq!(tw_fmt!("{composed} {card()}"), "flex items-center px-2 gap-2 flex rounded");
}

#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "`{button()}` (`flex items-center px-2`) and `{hidden}` (`hidden`) contain classes")]
fn different_classes_still_conflict() {
    let hidden = tw!("hidden");
    let _ = tw_fmt!("{button()} {hidden}");
}

#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "`hidden` conflicts with a class in `{composed}`")]
fn composed_still_conflicts_with_literal() {
    let composed = tw_fmt!("{button()} gap-2");
    let _ = tw_fmt!("hidden {composed}");
}

/// Output is normalized like `tw!`: single spaces, nothing for empty parts.
#[test]
fn output_is_normalized() {
    let none: Option<Tw> = None;
    assert_eq!(tw_fmt!("{none} flex {none}  {none}"), "flex");
    assert_eq!(tw_fmt!("{none}"), "");
    assert_eq!(tw_fmt!(" {} ", unchecked("")), "");
    assert_eq!(tw_fmt!("p-2 {} mt-2", unchecked("  a \n b ")), "p-2 a b mt-2");
    let x = tw!("flex");
    let s = tw_fmt!(
        "
        p-2
            {x}
        mt-2
        "
    );
    assert_eq!(s, "p-2 flex mt-2");
    assert_eq!(tw_fmt!("{x} content-['{{']  "), "flex content-['{{']");
}

#[test]
fn reverse_comparisons() {
    let t = tw!("flex");
    let s = tw_fmt!("flex");
    let owned = String::from("flex");
    assert!("flex" == t);
    assert!(*"flex" == t);
    assert!(owned == t);
    assert!(t == owned);
    assert!("flex" == s);
    assert!(*"flex" == s);
    assert!(owned == s);
    assert!("p-2" != t && "p-2" != s);
}

#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "`p-4` conflicts with a class in `{inner}`")]
fn composed_tw_string_keeps_its_keys() {
    let inner: TwString = tw_fmt!("flex {}", width(true));
    let _ = tw_fmt!("p-4 {inner}");
    let inner: TwString = tw_fmt!("flex p-2");
    let _ = tw_fmt!("p-4 {inner}");
}

#[test]
fn no_conflict_passes() {
    let a = width(true);
    let s = tw_fmt!("p-2 {a} {} {0}", unchecked("w-1/2"));
    assert_eq!(s, "p-2 w-full w-1/2 w-1/2");
    // the same argument twice repeats it on purpose
    let s = tw_fmt!("{0} p-2 {0}", width(false));
    assert_eq!(s, "w-4 p-2 w-4");
}

/// One argument per source in the function `tw_fmt!` generates: more than
/// seven must not be a `clippy::too_many_arguments` at the call site (CI runs
/// clippy on this file).
#[test]
fn many_sources_pass_clippy() {
    let (a, b, c, d) = (tw!("flex"), tw!("items-center"), tw!("px-2"), tw!("rounded"));
    let (e, f, g) = (tw!("gap-2"), tw!("w-full"), tw!("mt-2"));
    let s = tw_fmt!("{a} {b} {c} {d} {e} {f} {g} {}", true.then_some("relative"));
    assert_eq!(s, "flex items-center px-2 rounded gap-2 w-full mt-2 relative");
}

#[test]
fn equal_classes_are_equal() {
    const FLEX: Tw = tw!("flex");
    const PLAIN: Tw = tw!("group w-4 flex p-2");
    // `group` has no key; the placeholder is between two runs of the literal.
    let composed = tw!("group w-4 {FLEX} p-2");
    assert_eq!(composed, PLAIN);
    let set: std::collections::HashSet<Tw> = [composed, PLAIN].into();
    assert_eq!(set.len(), 1);
    assert_ne!(composed, tw!("group w-4 flex p-4"));
    // A `Tw` const is a pattern.
    assert!(matches!(composed, PLAIN));

    #[derive(tailwind_typed::TwVariant)]
    enum Size {
        #[tw("group w-4 {FLEX} p-2")]
        Composed,
    }
    assert_eq!(Size::Composed.tw(), PLAIN);
}

#[cfg_attr(not(debug_assertions), allow(dead_code))] // used by a debug-only test
struct Card {
    padded: bool,
}

impl tailwind_typed::TwClasses for Card {
    fn tw(&self) -> TwString {
        tw_fmt!("rounded {}", self.padded.then_some("p-2"))
    }
}

#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "`p-4` conflicts with a class in `{card}` (`rounded p-2`)")]
fn struct_value_is_checked_at_runtime() {
    let card = Card { padded: true };
    let _ = tw_fmt!("p-4 {card}");
}
