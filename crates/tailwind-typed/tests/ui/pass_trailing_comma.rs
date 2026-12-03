use tailwind_typed::{tw, Tw};

const BASE: Tw = tw!("flex p-2",);

fn main() {
    assert_eq!(BASE, "flex p-2");
    assert_eq!(tw!("gap-2",), "gap-2");
    #[rustfmt::skip]
    let multi_line = tw!(
        "items-center",
    );
    assert_eq!(multi_line, "items-center");
}
