use tailwind_typed::{tw, tw_fmt, Tw};

struct Segment {
    intent: Tw,
}
impl Segment {
    fn bg_class(&self) -> Tw {
        self.intent
    }
}

fn main() {
    let segment = Segment { intent: tw!("bg-white") };
    let base = tw!("flex");
    let s = tw_fmt!("{base} p-2 {segment.bg_class()} {}", tw!("w-full"));
    assert_eq!(s, "flex p-2 bg-white w-full");
    // braces inside an expression
    let full = true;
    let t = tw_fmt!("{if full { Some(tw!(\"w-full\")) } else { None }} {base}");
    assert_eq!(t, "w-full flex");
    // the same with a raw string, so the inner quotes need no escaping
    let r = tw_fmt!(r#"{if full { Some(tw!("w-full")) } else { None }} {base}"#);
    assert_eq!(r, "w-full flex");
    assert_eq!(tw!(r#"flex p-2"#), "flex p-2");
    // an argument used twice is evaluated once, as with format!
    let calls = std::cell::Cell::new(0);
    let next = || {
        calls.set(calls.get() + 1);
        Some(tw!("w-full"))
    };
    let other = || {
        calls.set(calls.get() + 1);
        Some(tw!("h-full"))
    };
    let _ = tw_fmt!("{0} p-2 {x}", next(), x = other());
    let _ = tw_fmt!("{0} {}", tw!("flex"));
    let _ = tw_fmt!("p-2 {x} {x}", x = None::<Tw>);
    let twice = tw_fmt!("{0} p-2 {0}", next());
    assert_eq!(twice, "w-full p-2 w-full");
    assert_eq!(calls.get(), 3);
}
