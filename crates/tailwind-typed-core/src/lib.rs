//! The checker behind `tailwind_typed::tw!`, usable without the proc macro
//! (tests, a future `cargo tw`).

pub mod check;
pub mod datatype;
pub mod manifest;

pub use check::{check, resolve, Diagnostic, Props};
pub use manifest::Manifest;
