//! Tailwind v4 classes checked at compile time against *your* Tailwind setup.
//!
//! ```ignore
//! use tailwind_typed::{tw, tw_fmt, Tw, TwVariant};
//!
//! const BADGE: Tw = tw!("inline-flex items-center gap-(--space-100)");
//!
//! #[derive(TwVariant)]
//! enum Size {
//!     #[tw("size-4")] Small,
//!     #[tw("size-6")] Large,
//! }
//!
//! rsx! { span { class: tw_fmt!("{BADGE} px-2 {size}") } }
//! ```
//!
//! - `tw!("…")` checks a literal and expands to a [`Tw`] constant.
//! - `#[derive(TwVariant)]` checks one literal per enum variant; `size.tw()`
//!   returns the variant's [`Tw`].
//! - `tw_fmt!("…")` checks its literal classes and expands to `format!(…)`, a
//!   `String`. Every `{…}` must be a checked class list ([`TwClasses`]): a
//!   [`Tw`], a `TwVariant` enum, an `Option` of those, or [`unchecked`] for a
//!   string built elsewhere. Conflicts between the parts are compile errors too.
//!
//! A class fails to compile when it:
//!
//! - is unknown to Tailwind (it would silently generate nothing),
//! - has an unknown variant, or a banned one/utility (project config),
//! - shares its name with a legacy CSS class that sets something different,
//! - conflicts with another class (`p-2 p-4`, `flex hidden`),
//! - references an undefined CSS variable (`p-(--spcae-100)`),
//! - passes a variable whose value doesn't match the property Tailwind picks
//!   (`bg-(--space-200)` → `background-color: 0.5rem`),
//! - hard-codes a hex color that a token already holds (`bg-[#caedd5]`).
//!
//! Everything it knows comes from `tw-manifest.json`, generated from the
//! pinned Tailwind's design system by `generator/tw-manifest.mjs`. The macro
//! looks for that file in the compiling crate's directory and its parents,
//! or at `$TAILWIND_TYPED_MANIFEST`.

use std::fmt;

pub use tailwind_typed_macros::{tw, tw_fmt, TwVariant};

/// A class list checked by `tw!` or `#[derive(TwVariant)]`. Only the macros
/// create one, so holding a `Tw` means the classes passed the check.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Tw {
    classes: &'static str,
    keys: &'static [u64],
}

impl Tw {
    #[doc(hidden)]
    pub const fn __new(classes: &'static str, keys: &'static [u64]) -> Self {
        Tw { classes, keys }
    }

    /// The classes, whitespace collapsed.
    pub const fn as_str(&self) -> &'static str {
        self.classes
    }

    #[doc(hidden)]
    pub const fn __tw_keys(&self) -> &'static [u64] {
        self.keys
    }
}

impl fmt::Display for Tw {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.classes)
    }
}

impl fmt::Debug for Tw {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "tw!({:?})", self.classes)
    }
}

impl AsRef<str> for Tw {
    fn as_ref(&self) -> &str {
        self.classes
    }
}

impl From<Tw> for String {
    fn from(t: Tw) -> String {
        t.classes.to_string()
    }
}

impl PartialEq<str> for Tw {
    fn eq(&self, other: &str) -> bool {
        self.classes == other
    }
}

impl PartialEq<&str> for Tw {
    fn eq(&self, other: &&str) -> bool {
        self.classes == *other
    }
}

/// What a `tw_fmt!` placeholder accepts.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a checked class list",
    label = "a tw_fmt! placeholder must be a checked class list",
    note = "use tw!(\"…\"), a #[derive(TwVariant)] enum, an Option of those, \
            or tailwind_typed::unchecked(…) for a class string built elsewhere"
)]
pub trait TwClasses {
    /// Conflict keys of every value this type can hold, if the type alone
    /// determines them (`TwVariant` enums). Checked when `tw_fmt!` is built.
    #[doc(hidden)]
    const __TW_ALTS: Option<&'static [&'static [u64]]> = None;

    /// The class string.
    fn tw_str(&self) -> &str;
}

impl TwClasses for Tw {
    fn tw_str(&self) -> &str {
        self.classes
    }
}

impl<T: TwClasses + ?Sized> TwClasses for &T {
    const __TW_ALTS: Option<&'static [&'static [u64]]> = T::__TW_ALTS;
    fn tw_str(&self) -> &str {
        (**self).tw_str()
    }
}

/// `None` contributes no classes: `tw_fmt!("{BASE} {}", full.then_some(W_FULL))`.
impl<T: TwClasses> TwClasses for Option<T> {
    const __TW_ALTS: Option<&'static [&'static [u64]]> = T::__TW_ALTS;
    fn tw_str(&self) -> &str {
        self.as_ref().map_or("", T::tw_str)
    }
}

/// A class string that was not checked, for `tw_fmt!` placeholders whose
/// value comes from outside (a caller's `class` prop, legacy code).
/// Neither its classes nor its conflicts with the other parts are checked.
#[derive(Clone, Copy, Debug)]
pub struct Unchecked<'a>(&'a str);

/// Marks a class string as deliberately unchecked: `tw_fmt!("{BASE} {}", unchecked(&class))`.
pub fn unchecked(classes: &str) -> Unchecked<'_> {
    Unchecked(classes)
}

impl Unchecked<'_> {
    #[doc(hidden)]
    pub const fn __tw_keys(&self) -> &'static [u64] {
        &[]
    }
}

impl TwClasses for Unchecked<'_> {
    fn tw_str(&self) -> &str {
        self.0
    }
}

#[cfg(feature = "dioxus")]
impl dioxus_core::IntoAttributeValue for Tw {
    fn into_value(self) -> dioxus_core::AttributeValue {
        dioxus_core::AttributeValue::Text(self.classes.to_string())
    }
}

/// Used by the macro expansions. Not public API.
#[doc(hidden)]
pub mod __private {
    pub use crate::TwClasses;

    pub const fn contains(keys: &[u64], key: u64) -> bool {
        let mut i = 0;
        while i < keys.len() {
            if keys[i] == key {
                return true;
            }
            i += 1;
        }
        false
    }

    pub const fn intersects(a: &[u64], b: &[u64]) -> bool {
        let mut i = 0;
        while i < a.len() {
            if contains(b, a[i]) {
                return true;
            }
            i += 1;
        }
        false
    }

    /// Does any value of the type contain `key`?
    pub const fn alts_contain(alts: Option<&[&[u64]]>, key: u64) -> bool {
        let Some(alts) = alts else { return false };
        let mut i = 0;
        while i < alts.len() {
            if contains(alts[i], key) {
                return true;
            }
            i += 1;
        }
        false
    }

    /// Can a value of the type conflict with `keys`?
    pub const fn alts_intersect(alts: Option<&[&[u64]]>, keys: &[u64]) -> bool {
        let Some(alts) = alts else { return false };
        let mut i = 0;
        while i < alts.len() {
            if intersects(alts[i], keys) {
                return true;
            }
            i += 1;
        }
        false
    }

    /// Can values of the two types conflict?
    pub const fn alts_alts_intersect(a: Option<&[&[u64]]>, b: Option<&[&[u64]]>) -> bool {
        let Some(a) = a else { return false };
        let mut i = 0;
        while i < a.len() {
            if alts_intersect(b, a[i]) {
                return true;
            }
            i += 1;
        }
        false
    }
}
