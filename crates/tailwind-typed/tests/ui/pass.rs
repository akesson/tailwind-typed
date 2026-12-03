use tailwind_typed::{tw, tw_fmt};

const BADGE: &str = tw!("inline-flex items-center gap-(--space-100) px-(--space-200) font-(--font-weight-medium)");

fn main() {
    assert_eq!(BADGE, "inline-flex items-center gap-(--space-100) px-(--space-200) font-(--font-weight-medium)");
    assert_eq!(tw!("  flex\n   p-2  "), "flex p-2");
    let _ = tw!("bg-(--success-200) md:font-medium max-w-[30rem] [&:hover]:underline");

    let surface = tw!("bg-white");
    let full_width = true;
    let s: String = tw_fmt!("{BADGE} p-2 {surface} {}", if full_width { tw!("w-full") } else { "" });
    assert_eq!(s, format!("{BADGE} p-2 bg-white w-full"));
}
