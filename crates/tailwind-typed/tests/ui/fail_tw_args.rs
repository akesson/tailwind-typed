use tailwind_typed::tw;

fn main() {
    // One trailing comma is fine; anything else after the literal is not.
    let _ = tw!("flex", "p-2");
    let _ = tw!("flex",,);
}
