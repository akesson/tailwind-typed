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

#[test]
#[cfg(debug_assertions)]
#[should_panic(expected = "both contain `w-full`")]
fn duplicate_across_parts() {
    let a = width(true);
    let _ = tw_fmt!("{a} {}", width(true));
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
    let card = Card { padded: false };
    assert_eq!(tw_fmt!("p-4 {card}"), "p-4 rounded ");
    let card = Card { padded: true };
    let _ = tw_fmt!("p-4 {card}");
}
