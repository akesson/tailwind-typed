use tailwind_typed::tw_fmt;

fn main() {
    let class = String::from("p-2");
    let _ = tw_fmt!("flex {class}");
    let built: &str = "w-full";
    let _ = tw_fmt!("flex {}", built);
}
