use tailwind_typed::{tw, tw_fmt};

struct Segment {
    intent: &'static str,
}
impl Segment {
    fn bg_class(&self) -> &'static str {
        self.intent
    }
}
enum Size {
    Md,
}
impl Size {
    fn classname(&self) -> &'static str {
        match self {
            Size::Md => "text-sm",
        }
    }
}

fn main() {
    let segment = Segment { intent: tw!("bg-white") };
    let base = tw!("flex");
    let s = tw_fmt!("{base} p-2 {segment.bg_class()} {Size::Md.classname()} {}", "w-full");
    assert_eq!(s, "flex p-2 bg-white text-sm w-full");
    // braces inside an expression, and a format spec on a plain name
    let full = true;
    let t = tw_fmt!("{if full { \"w-full\" } else { \"\" }} {base:>4}");
    assert_eq!(t, "w-full flex");
    // the same with a raw string, so the inner quotes need no escaping
    let r = tw_fmt!(r#"{if full { "w-full" } else { "" }} {base}"#);
    assert_eq!(r, "w-full flex");
    assert_eq!(tw!(r#"flex p-2"#), "flex p-2");
}
