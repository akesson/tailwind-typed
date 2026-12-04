use tailwind_typed::{tw, tw_fmt, Tw, TwVariant};

// A class is text: any character can be in an arbitrary value.
const CHECK: Tw = tw!("before:content-['✓'] flex");

#[derive(TwVariant)]
enum Bullet {
    #[tw("content-['•']")]
    Dot,
    #[tw("content-['→_é']")]
    Arrow,
}

fn main() {
    assert_eq!(CHECK, "before:content-['✓'] flex");
    assert_eq!(tw!("{CHECK} p-2"), "before:content-['✓'] flex p-2");
    assert_eq!(Bullet::Arrow.tw(), "content-['→_é']");
    let on = true;
    assert_eq!(
        tw_fmt!("font-['Ünïcode'] {} {}", Bullet::Dot, if on { "after:content-['😀']" } else { "" }),
        "font-['Ünïcode'] content-['•'] after:content-['😀']"
    );
}
