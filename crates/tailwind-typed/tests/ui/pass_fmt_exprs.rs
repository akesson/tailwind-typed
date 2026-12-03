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
}
