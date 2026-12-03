use tailwind_typed::{tw, tw_fmt, Tw};

const PAD: Tw = tw!("p-4");

fn main() {
    let full = true;
    let _ = tw_fmt!("p-2 {}", if full { "w-ful" } else { "w-4" });
    let _ = tw_fmt!("w-4 {}", if full { "w-full" } else { "" });
    let _ = tw_fmt!("{} {}", full.then_some("w-full"), if full { "w-4" } else { "" });
    let _ = tw_fmt!("{} {PAD}", if full { "p-2" } else { "" });
    let _ = tw_fmt!("{} flex", full.then_some(PAD), );
    let _ = tw_fmt!("p-2 {}", full.then_some(PAD));
    let _ = tw_fmt!(r#"{if full { "font-medum" } else { "" }} p-2"#);
    let _ = tw_fmt!("{} p-2", "{PAD}");
}
