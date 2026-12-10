//! The checker behind `tailwind_typed::tw!`, usable without the proc macro
//! (tests, `cargo tw`).

mod check;
mod datatype;
pub mod format;
pub mod legacy;
pub mod length;
mod manifest;
mod named;
pub mod project;
#[cfg(feature = "syn")]
pub mod tails;

pub use check::{
    check, check_classes, check_classes_in, conflict_reason, fnv1a, resolve, tokenize, Checked, ClassKey, Diagnostic,
    Props,
};
pub use manifest::{content_hash, Manifest, MANIFEST_FILE, MANIFEST_VERSION};
