//! Checks class lists read from stdin (one per line) against a manifest:
//!   cargo run --example check_lines -- path/to/tw-manifest.json < classes.txt
use std::io::Read;

fn main() {
    let path = std::env::args().nth(1).expect("usage: check_lines <tw-manifest.json> < lines");
    let m = tailwind_typed_core::Manifest::from_json(&std::fs::read_to_string(path).unwrap()).unwrap();
    let mut input = String::new();
    std::io::stdin().read_to_string(&mut input).unwrap();
    for line in input.lines() {
        for d in tailwind_typed_core::check(&m, line) {
            println!("{:<28} {}", &line[d.start..d.end], d.message);
        }
    }
}
