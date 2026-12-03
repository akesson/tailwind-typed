//! Type-qualified consts with any type name: `{Item::CLS}` may name a generic
//! parameter, so `tw_fmt!` checks it in an inline `const` block.
use tailwind_typed::{tw, tw_fmt, Tw, TwString};

trait HasCls {
    const CLS: Tw;
}

struct Button;
impl HasCls for Button {
    const CLS: Tw = tw!("rounded px-2");
}
impl Button {
    const BASE: Tw = tw!("inline-flex");
}

fn generic<Item: HasCls>() -> TwString {
    tw_fmt!("{Item::CLS} flex")
}

fn generic_arg<Item: HasCls>(full: bool) -> TwString {
    tw_fmt!("flex {}", if full { Item::CLS } else { tw!("w-4") })
}

mod styles {
    use tailwind_typed::{tw, Tw};
    pub const CARD: Tw = tw!("shadow");
}

// `tw!` still takes a concrete type's const
const BUTTON: Tw = tw!("{Button::BASE} {styles::CARD} gap-2");

fn main() {
    assert_eq!(generic::<Button>(), "rounded px-2 flex");
    assert_eq!(generic_arg::<Button>(true), "flex rounded px-2");
    assert_eq!(BUTTON, "inline-flex shadow gap-2");
    assert_eq!(tw_fmt!("{Button::BASE} {styles::CARD} p-2"), "inline-flex shadow p-2");
}
