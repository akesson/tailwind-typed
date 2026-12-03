use tailwind_typed::{tw, tw_fmt, Tw, TwString, TwVariant};

const BASE: Tw = tw!("flex items-center");
const W_FULL: Tw = tw!("w-full");
// tw! joins consts at compile time
const CARD: Tw = tw!("{BASE} rounded p-4");
const WIDE_CARD: Tw = tw!(
    "{CARD}
     {W_FULL}"
);

#[derive(TwVariant, Clone, Copy)]
enum Size {
    #[tw("{BASE} size-4")]
    Small,
    #[tw("size-6")]
    Large,
}
const SMALL: Size = Size::Small;
const SIZED: Tw = tw!("{SMALL} gap-2");

/// A helper returns a checked, composable class list.
fn button(full: bool) -> TwString {
    tw_fmt!("{BASE} {}", if full { "w-full" } else { "w-auto" })
}

fn main() {
    assert_eq!(CARD, "flex items-center rounded p-4");
    assert_eq!(WIDE_CARD, "flex items-center rounded p-4 w-full");
    assert_eq!(Size::Small.tw(), "flex items-center size-4");
    assert_eq!(SIZED, "flex items-center size-4 gap-2");

    // literal branches
    let full = true;
    assert_eq!(button(full), "flex items-center w-full");
    assert_eq!(tw_fmt!("p-2 {}", if !full { "w-full" }), "p-2 ");
    assert_eq!(tw_fmt!("p-2 {}", if full { "w-full" }), "p-2 w-full");
    // one `else`-less `if` makes every branch optional
    assert_eq!(tw_fmt!("p-2 {}", if !full { "w-full" } else if full { "w-4" }), "p-2 w-4");
    let pick = |n: u8| tw_fmt!("p-2 {}", match n { 0 => if full { "w-full" }, 1 => None, _ => "w-4" });
    assert_eq!([pick(0), pick(1), pick(2)].map(String::from), ["p-2 w-full", "p-2 ", "p-2 w-4"]);
    assert_eq!(tw_fmt!("p-2 {}", full.then_some("w-full")), "p-2 w-full");
    assert_eq!(tw_fmt!("p-2 {}", full.then(|| "w-full")), "p-2 w-full");
    assert_eq!(tw_fmt!("p-2 {}", Some("w-full")), "p-2 w-full");
    assert_eq!(tw_fmt!("p-2 {}", "w-full"), "p-2 w-full");
    let size = Size::Large;
    let s = tw_fmt!(
        "p-2 {}",
        match size {
            Size::Small => "text-sm",
            Size::Large => {
                "text-lg"
            }
        }
    );
    assert_eq!(s, "p-2 text-lg");
    assert_eq!(tw_fmt!("p-2 {}", if full { W_FULL } else { tw!("w-4") }), "p-2 w-full");
    // inline in the format string
    assert_eq!(tw_fmt!(r#"p-2 {if full { "w-full" } else { "" }}"#), "p-2 w-full");

    // a TwString composes
    let b = button(false);
    let row = tw_fmt!("{b} mt-2");
    assert_eq!(row, "flex items-center w-auto mt-2");
    assert_eq!(tw_fmt!("{row} gap-4"), "flex items-center w-auto mt-2 gap-4");
    let owned: String = row.clone().into();
    assert_eq!(owned, row.as_str());
    assert_eq!(&*row, "flex items-center w-auto mt-2");
    assert_eq!(TwString::from(CARD), "flex items-center rounded p-4");

    // group / peer markers
    let _ = tw!("group flex group-focus:p-2");
    let _ = tw!("peer/email peer-checked/email:flex");

    // braces inside a class are characters of it, written as Tailwind sees them
    assert_eq!(tw!("content-['{'] p-2"), "content-['{'] p-2");
    let x = tw!("flex");
    assert_eq!(tw_fmt!("content-['}'] {x}"), "content-['}'] flex");
    assert_eq!(tw_fmt!("{x} content-['{{']"), "flex content-['{{']");
}
