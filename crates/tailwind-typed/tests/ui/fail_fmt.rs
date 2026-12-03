use tailwind_typed::{tw, tw_fmt};

fn main() {
    let n = 2;
    let extra = tw!("flex");
    let _ = tw_fmt!("{extra} p-{n}");
    let _ = tw_fmt!("{extra} font-medum");
    let _ = tw_fmt!("{extra:>4} p-2");
    let _ = tw_fmt!("{} {} p-2", extra);
    let _ = tw_fmt!("p-2", extra);
}
fn exprs() {
    let s = tw!("flex");
    let _ = tw_fmt!("{s.len(} p-2");
    let _ = tw_fmt!("p-{s.as_str()}");
}
fn raw() {
    let _ = tailwind_typed::tw!(r#"flex font-medum"#);
}
