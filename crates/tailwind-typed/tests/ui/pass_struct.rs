use tailwind_typed::{tw, tw_fmt, Tw, TwClasses, TwString, TwVariant};

#[derive(TwVariant, Clone, Copy)]
enum Size {
    #[tw("size-4")]
    Small,
    #[tw("size-6")]
    Large,
}

const BASE: Tw = tw!("inline-flex items-center");

/// Classes computed from the struct's data.
struct Button {
    size: Size,
    full: bool,
}

impl TwClasses for Button {
    fn tw(&self) -> TwString {
        tw_fmt!("{BASE} {self.size} {}", self.full.then_some("w-full"))
    }
}

/// Generic code over anything with classes.
fn wrap(inner: &impl TwClasses) -> TwString {
    tw_fmt!("{inner} mt-2")
}

/// Counts its `tw()` calls.
struct Counted(std::cell::Cell<u32>);

impl TwClasses for Counted {
    fn tw(&self) -> TwString {
        self.0.set(self.0.get() + 1);
        tw_fmt!("flex")
    }
}

fn main() {
    let button = Button { size: Size::Large, full: true };
    assert_eq!(button.tw(), "inline-flex items-center size-6 w-full");
    assert_eq!(tw_fmt!("{button} mt-2"), "inline-flex items-center size-6 w-full mt-2");
    assert_eq!(tw_fmt!("{} mt-2", &button), "inline-flex items-center size-6 w-full mt-2");
    let none: Option<Button> = None;
    assert_eq!(tw_fmt!("{none} mt-2"), " mt-2");
    assert_eq!(wrap(&Button { size: Size::Small, full: false }), "inline-flex items-center size-4  mt-2");
    // the enum's own `tw()` still returns its `Tw`
    let t: Tw = Size::Small.tw();
    assert_eq!(t, "size-4");
    assert_eq!(TwClasses::tw(&Size::Small), "size-4");
    assert_eq!(TwClasses::tw(&BASE), "inline-flex items-center");
    // an argument used twice is read once, as with format!
    let counted = Counted(Default::default());
    assert_eq!(tw_fmt!("{0} p-2 {0}", &counted), "flex p-2 flex");
    assert_eq!(counted.0.get(), 1);
}
