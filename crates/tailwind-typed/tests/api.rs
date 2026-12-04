//! What `Tw` and `TwString` are to the code that holds them: strings to show,
//! compare, hash and pass on.
use std::collections::HashSet;

use tailwind_typed::{tw, tw_fmt, unchecked, Tw, TwClasses, TwString, TwVariant};

const CARD: Tw = tw!("flex  p-2");

#[derive(TwVariant, Clone, Copy)]
enum Size {
    #[tw("size-4")]
    Small,
    #[tw("size-6")]
    Large,
}

#[test]
fn a_tw_is_its_classes() {
    // Whitespace collapsed.
    assert_eq!(CARD.as_str(), "flex p-2");
    assert_eq!(CARD.to_string(), "flex p-2");
    assert_eq!(format!("{CARD:?}"), "tw!(\"flex p-2\")");
    let as_ref: &str = CARD.as_ref();
    assert_eq!(as_ref, "flex p-2");
    assert_eq!(String::from(CARD), "flex p-2");
    let owned = String::from("flex p-2");
    assert!(CARD == *"flex p-2" && CARD == "flex p-2" && CARD == owned);
    assert!(CARD != "flex");
}

#[test]
fn a_tw_is_a_value() {
    let copy = CARD;
    assert_eq!(copy, CARD);
    assert_ne!(tw!("flex"), tw!("grid"));
    let set: HashSet<Tw> = [CARD, copy, tw!("flex p-2"), tw!("grid")].into();
    assert_eq!(set.len(), 2);
    assert_eq!(Size::Small.tw(), "size-4");
    assert_eq!(Size::Large.tw(), tw!("size-6"));
}

#[test]
fn a_tw_string_is_its_classes() {
    let s: TwString = tw_fmt!("{CARD} {}", Size::Large);
    assert_eq!(s.as_str(), "flex p-2 size-6");
    assert_eq!(s.to_string(), "flex p-2 size-6");
    assert_eq!(format!("{s:?}"), "tw_fmt!(\"flex p-2 size-6\")");
    // A `str` by deref.
    assert_eq!(s.len(), 15);
    assert!(s.contains("size-6") && s.split(' ').count() == 3);
    let as_ref: &str = s.as_ref();
    assert_eq!(as_ref, "flex p-2 size-6");
    let owned = String::from("flex p-2 size-6");
    assert!(s == *"flex p-2 size-6" && s == "flex p-2 size-6" && s == owned);
    assert_eq!(String::from(s), "flex p-2 size-6");
    assert_eq!(TwString::default(), "");
}

#[test]
fn a_tw_string_is_a_value() {
    let a = tw_fmt!("flex {}", Size::Small);
    let b = tw_fmt!("{} size-4", tw!("flex"));
    // Equal classes are equal, however they were put together.
    assert_eq!(a, b);
    assert_eq!(a.clone(), a);
    assert_ne!(a, tw_fmt!("flex"));
    let set: HashSet<TwString> = [a, b, TwString::from(CARD)].into();
    assert_eq!(set.len(), 2);
    assert_eq!(TwString::from(CARD), "flex p-2");
}

/// `tw()` on each kind of placeholder value: what `tw_fmt!("{value}")` is.
#[test]
fn every_placeholder_value_has_its_classes() {
    assert_eq!(TwClasses::tw(&CARD), "flex p-2");
    assert_eq!(TwClasses::tw(&Size::Small), "size-4");
    assert_eq!(TwClasses::tw(&&Size::Large), "size-6");
    assert_eq!(tw_fmt!("flex").tw(), "flex");
    assert_eq!(Some(CARD).tw(), "flex p-2");
    assert_eq!(None::<Tw>.tw(), "");
    assert_eq!(Some(Size::Small).tw(), "size-4");
    // Unchecked classes are as given: `tw_fmt!` normalizes them, `tw()` doesn't.
    assert_eq!(unchecked(" legacy  card ").tw(), " legacy  card ");
    assert_eq!(tw_fmt!("{}", unchecked(" legacy  card ")), "legacy card");
    assert_eq!(format!("{:?}", unchecked("x")), "Unchecked(\"x\")");
}

#[cfg(feature = "dioxus")]
#[test]
fn rsx_takes_them_as_class_attributes() {
    use dioxus_core::{AttributeValue, IntoAttributeValue};
    assert_eq!(CARD.into_value(), AttributeValue::Text("flex p-2".into()));
    assert_eq!(tw_fmt!("{CARD} {}", Size::Small).into_value(), AttributeValue::Text("flex p-2 size-4".into()));
}
