//! The same class in the literal and a part, or in two parts, is no conflict:
//! a conflict is two *different* classes setting the same properties.
use tailwind_typed::{tw, tw_fmt, Tw, TwString, TwVariant};

const ROW: Tw = tw!("flex items-center");
const CARD: Tw = tw!("flex rounded");
// the `tw!` const join
const ROW_CARD: Tw = tw!("{ROW} {CARD}");
const FLEX_ROW: Tw = tw!("flex {ROW}");

#[derive(TwVariant, Clone, Copy)]
enum Layout {
    #[tw("flex gap-2")]
    Row,
    #[tw("flex flex-col")]
    Column,
}

struct Styles;
impl Styles {
    const CARD: Tw = tw!("flex rounded");
    fn card(&self) -> TwString {
        // `Self::` const, in the inline `const` block
        tw_fmt!("flex {Self::CARD} {ROW}")
    }
}

trait HasCls {
    const CLS: Tw;
}
impl HasCls for Styles {
    const CLS: Tw = tw!("flex p-2");
}
fn generic<T: HasCls>(layout: Layout) -> TwString {
    // generic const and a `TwVariant` (generic fn's inline `const`)
    tw_fmt!("flex {T::CLS} {layout}")
}

fn main() {
    assert_eq!(ROW_CARD, "flex items-center flex rounded");
    assert_eq!(FLEX_ROW, "flex flex items-center");
    // `const` items: literal vs const, const vs const
    assert_eq!(tw_fmt!("flex {ROW} {CARD}"), "flex flex items-center flex rounded");
    // literal branches, checked by the macro
    let full = true;
    assert_eq!(tw_fmt!("flex {}", if full { "flex p-2" } else { "" }), "flex flex p-2");
    assert_eq!(tw_fmt!("{} {}", full.then_some("flex"), if full { "flex" } else { "" }), "flex flex");
    // `TwVariant` alternatives vs the literal and a const
    let layout = Layout::Column;
    assert_eq!(tw_fmt!("flex {layout} {ROW}"), "flex flex flex-col flex items-center");
    assert_eq!(Styles.card(), "flex flex rounded flex items-center");
    assert_eq!(generic::<Styles>(Layout::Row), "flex flex p-2 flex gap-2");
}
