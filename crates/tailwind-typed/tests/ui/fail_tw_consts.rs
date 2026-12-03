use tailwind_typed::{tw, Tw};

const BASE: Tw = tw!("flex p-2");
const HIDE: Tw = tw!("hidden");

const A: Tw = tw!("{BASE} p-4");
const B: Tw = tw!("{BASE} {HIDE}");

struct S;
impl S {
    const X: Tw = tw!("flex");
    const Y: Tw = tw!("{Self::X} p-2");
}

fn main() {
    let base = BASE;
    let _ = base;
    let _ = tw!("{base} p-4");
    let _ = (A, B, S::Y);
}
