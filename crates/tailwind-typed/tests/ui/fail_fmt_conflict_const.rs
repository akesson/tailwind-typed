use tailwind_typed::{tw, tw_fmt, Tw};

const BASE: Tw = tw!("flex p-4");
const HIDE: Tw = tw!("hidden");

fn main() {
    let _ = Styles.card();
    let _ = tw_fmt!("{BASE} p-2");
    let _ = tw_fmt!("{BASE} gap-2 {HIDE}");
}

struct Styles;
impl Styles {
    const CARD: Tw = tw!("rounded p-4");
    fn card(&self) -> tailwind_typed::TwString {
        tw_fmt!("{Self::CARD} p-2")
    }
}
