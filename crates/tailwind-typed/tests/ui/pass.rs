use tailwind_typed::{tw, tw_fmt, unchecked, Tw, TwString, TwVariant};

const BADGE: Tw = tw!("inline-flex items-center gap-(--space-100) px-(--space-200) font-(--font-weight-medium)");
const W_FULL: Tw = tw!("w-full");

#[derive(TwVariant, Clone, Copy)]
enum Size {
    #[tw("size-4")]
    Small,
    #[tw("size-6 text-lg")]
    Large,
}

fn main() {
    assert_eq!(BADGE, "inline-flex items-center gap-(--space-100) px-(--space-200) font-(--font-weight-medium)");
    assert_eq!(tw!("  flex\n   p-2  "), "flex p-2");
    assert_eq!(tw!("flex").as_str(), "flex");
    let _ = tw!("bg-(--success-200) md:font-medium max-w-[30.1rem] [&:hover]:underline");

    let surface = tw!("bg-white");
    let full_width = true;
    let s = tw_fmt!("{BADGE} p-2 {surface} {}", full_width.then_some(W_FULL));
    assert_eq!(s, format!("{BADGE} p-2 bg-white w-full"));
    let none: Option<Tw> = None;
    assert_eq!(tw_fmt!("flex {none}"), "flex");
    // `tw_fmt!` output is normalized like `tw!`: single spaces, nothing for `None`
    assert_eq!(tw_fmt!("{none} flex {none}  {none}"), "flex");
    assert_eq!(tw_fmt!("  flex\n   {surface}  "), "flex bg-white");
    // the reverse comparisons
    assert!("flex" == tw!("flex") && String::from("flex") == tw_fmt!("flex"));

    // TwVariant: `.tw()`, and as a placeholder
    let size = Size::Large;
    assert_eq!(size.tw(), "size-6 text-lg");
    assert_eq!(Size::Small.tw().as_str(), "size-4");
    assert_eq!(tw_fmt!("{BADGE} {size}"), format!("{BADGE} size-6 text-lg"));
    assert_eq!(tw_fmt!("p-2 {Size::Small}"), "p-2 size-4");

    // a class string from outside, explicitly unchecked
    let class = String::from("legacy-thing");
    assert_eq!(tw_fmt!("flex {}", unchecked(&class)), "flex legacy-thing");
    // named arguments, positional index reuse
    assert_eq!(tw_fmt!("{a} {0}", W_FULL, a = surface), "bg-white w-full");
}

struct Styles;
impl Styles {
    const CARD: Tw = tw!("rounded p-4");
    fn card(&self) -> TwString {
        // `Self::CARD` is checked by value in an inline const block
        tw_fmt!("{Self::CARD} flex")
    }
}

#[allow(dead_code)]
fn local_consts() -> TwString {
    const LOCAL: Tw = tw!("gap-2");
    let _ = Styles.card();
    tw_fmt!("{LOCAL} {Styles::CARD} flex")
}

trait HasCls {
    const CLS: Tw;
}
#[allow(dead_code)]
fn generic<T: HasCls>() -> TwString {
    tw_fmt!("{T::CLS} flex")
}
