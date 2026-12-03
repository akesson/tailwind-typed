use tailwind_typed::{tw_fmt, TwClasses, TwString};

struct Button {
    full: bool,
}

impl TwClasses for Button {
    fn tw(&self) -> TwString {
        tw_fmt!("flex {}", self.full.then_some("w-full"))
    }
}

const PRIMARY: Button = Button { full: true };

fn main() {
    // an UPPER_CASE placeholder is read as a Tw/TwVariant const
    let _ = tw_fmt!("{PRIMARY} mt-2");
    // a lowercase binding works
    let primary = PRIMARY;
    let _ = tw_fmt!("{primary} mt-2");
}
