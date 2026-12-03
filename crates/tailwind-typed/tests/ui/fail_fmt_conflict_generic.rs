use tailwind_typed::{tw, tw_fmt, Tw, TwString};

trait HasCls {
    const CLS: Tw;
}

struct Card;
impl HasCls for Card {
    const CLS: Tw = tw!("flex p-4");
}

// A multi-letter generic parameter: checked in an inline `const` block when
// the fn is instantiated. `flex` in both is fine, `p-2` against `p-4` is not.
fn generic<Item: HasCls>() -> TwString {
    tw_fmt!("{Item::CLS} p-2 flex")
}

fn main() {
    let _ = generic::<Card>();
}
