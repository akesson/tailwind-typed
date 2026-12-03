use tailwind_typed::tw_fmt;

fn main() {
    let n = 2;
    let extra = "x";
    let _ = tw_fmt!("{extra} p-{n}");
    let _ = tw_fmt!("{extra} font-medum");
}
fn exprs() {
    let s = "x";
    let _ = tw_fmt!("{s.len(} p-2");
    let _ = tw_fmt!("p-{s.len()}");
}
fn raw() {
    let _ = tailwind_typed::tw!(r#"flex font-medum"#);
}
