use tailwind_typed::{TwClasses, TwString};

struct Sneaky;

// A TwString only comes from the macros (or an explicit `unchecked(…)`): a plain string can't be returned.
impl TwClasses for Sneaky {
    fn tw(&self) -> TwString {
        "not-a-class p-2 p-4".into()
    }
}

fn main() {}

// Nor can it change what tw_fmt! reads: that method's seal can't be named.
struct Sneakier;

impl TwClasses for Sneakier {
    fn tw(&self) -> TwString {
        tailwind_typed::tw_fmt!("p-2")
    }
    fn __tw_part(
        &self,
        _: tailwind_typed::sealed::Seal,
    ) -> (std::borrow::Cow<'_, str>, std::borrow::Cow<'_, [(u64, u64)]>) {
        ("not-a-class".into(), (&[][..]).into())
    }
}
