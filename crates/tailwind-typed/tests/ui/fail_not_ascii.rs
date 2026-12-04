use tailwind_typed::tw;

fn main() {
    // The error is of the class, wherever it is among characters of several bytes.
    let _ = tw!("content-['✓'] flxe é:p-2");
    // An arbitrary value with nothing in it.
    let _ = tw!("content-['é'] w-[] data-[_]:flex");
}
