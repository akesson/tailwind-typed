use tailwind_typed::{tw, tw_fmt, Tw};

const X: Tw = tw!("flex");

fn main() {
    // Braces inside a quoted string in a class (a Tailwind arbitrary value) are text.
    assert_eq!(tw!("content-['{}'] p-2"), "content-['{}'] p-2");
    assert_eq!(tw!("after:content-[\"{x}\"]"), "after:content-[\"{x}\"]");
    // The quote ends with the class: placeholders after it still count.
    assert_eq!(tw!("content-['{}'] {X}"), "content-['{}'] flex");
    let full = true;
    assert_eq!(
        tw_fmt!("content-['{}'] {X} {if full { \"w-full\" } else { \"\" }}"),
        "content-['{}'] flex w-full"
    );
}
