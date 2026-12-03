use tailwind_typed::{tw, tw_fmt};

fn main() {
    let full = true;
    // a nested tw! with a trailing comma is still seen by the compile-time conflict check
    let _ = tw_fmt!("p-2 {}", if full { tw!("p-4",) } else { tw!("p-6",) });
}
