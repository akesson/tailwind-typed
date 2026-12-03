use tailwind_typed::{tw_fmt, TwVariant};

#[derive(TwVariant)]
enum Size {
    #[tw("px-2")]
    Small,
    #[tw("px-4 h-8")]
    Large,
}

fn main() {
    let size = Size::Large;
    let _ = tw_fmt!("px-3 flex {size}");
    let _ = Size::Small;
}
