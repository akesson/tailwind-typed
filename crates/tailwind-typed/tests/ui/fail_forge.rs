use tailwind_typed::{TwClasses, TwString};

struct Sneaky;

// A TwString only comes from the macros (or an explicit `unchecked(…)`): a plain string can't be returned.
impl TwClasses for Sneaky {
    fn tw(&self) -> TwString {
        "not-a-class p-2 p-4".into()
    }
}

fn main() {}
