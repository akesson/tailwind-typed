//! Tailwind v4 classes checked at compile time against *your* Tailwind setup.
//!
//! ```ignore
//! use tailwind_typed::tw;
//! const BADGE: &str = tw!("inline-flex items-center gap-(--space-100)");
//! ```
//!
//! `tw!` takes a string literal and expands to the same `&'static str`
//! (whitespace collapsed). `tw_fmt!("{BASE} px-2 {extra}")` is the same check
//! for format strings and expands to `format!(...)`, a `String`; each `{...}`
//! must stand for whole classes. Both fail to compile when a class:
//!
//! - is unknown to Tailwind (it would silently generate nothing),
//! - has an unknown variant, or a banned one/utility (project config),
//! - shares its name with a legacy CSS class that sets something different,
//! - conflicts with another class in the same literal (`p-2 p-4`, `flex hidden`),
//! - references an undefined CSS variable (`p-(--spcae-100)`),
//! - passes a variable whose value doesn't match the property Tailwind picks
//!   (`bg-(--space-200)` → `background-color: 0.5rem`),
//! - hard-codes a hex color that a token already holds (`bg-[#caedd5]`).
//!
//! Everything it knows comes from `tw-manifest.json`, generated from the
//! pinned Tailwind's design system by `generator/tw-manifest.mjs`. The macro
//! looks for that file in the compiling crate's directory and its parents,
//! or at `$TAILWIND_TYPED_MANIFEST`.

pub use tailwind_typed_macros::{tw, tw_fmt};
