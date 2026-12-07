//! Tailwind v4 classes checked at compile time against *your* Tailwind setup.
//!
//! ```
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
//! let size = Size::Large;
//! let class = tw_fmt!("{BADGE} px-2 {size}"); // rsx! { span { class: class } }
//! assert_eq!(class, "inline-flex items-center gap-(--space-100) px-2 size-6");
//! ```
//!
//! - `tw!("…")` checks a literal and expands to a [`Tw`] constant;
//!   `tw!("{BASE} p-4")` joins other `Tw` consts at compile time.
//! - `#[derive(TwVariant)]` checks one literal per enum variant; `size.tw()`
//!   returns the variant's [`Tw`].
//! - `tw_fmt!("…")` checks its literal classes and expands to a [`TwString`].
//!   Every `{…}` must be a checked class list ([`TwClasses`]): a [`Tw`], a
//!   [`TwString`], a `TwVariant` enum, a string literal (also in `if`/`match`
//!   branches), an `Option` of those, your own type implementing
//!   [`TwClasses`] (classes computed from its data), or [`unchecked`] for a
//!   string built elsewhere. Conflicts between the parts are compile errors where the
//!   classes are known at compile time, and debug-build panics otherwise.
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
//! `tw_px!` and `tw_rem!` are a custom property's length as a number, for
//! the maths that Rust does with a token. The value is the manifest's;
//! `var(--other)` is followed, and 1rem is 16px. The number is a float
//! literal without a suffix: an `f32` or an `f64` as its place asks.
//!
//! ```
//! use tailwind_typed::{tw_px, tw_rem};
//!
//! // --space-200: 0.5rem
//! const GAP_PX: f64 = tw_px!("--space-200");
//! const GAP_REM: f32 = tw_rem!("--space-200");
//! const INNER_REM: f32 = 18.75 - 2.0 * tw_rem!("--space-200");
//! assert_eq!((GAP_PX, GAP_REM, INNER_REM), (8.0, 0.5, 17.75));
//! assert_eq!(tw_px!("--space-200") as usize, 8);
//! ```
//!
//! They fail to compile when the property is undefined, is not a length in px
//! or rem (a color, `calc(…)`, `50%`), has another value somewhere (under
//! `.dark`, in a media query), is defined on some elements only, or is set
//! outside CSS (`extra_vars`). A property of a legacy stylesheet keeps its
//! number when the stylesheet changes, until `cargo tw manifest` runs: the
//! build doesn't follow legacy stylesheets, `cargo tw check` does.
//!
//! Everything it knows comes from `tw-manifest.json`, generated from the
//! pinned Tailwind's design system by `cargo tw manifest`. The macro uses the
//! manifest of the compiling crate's project: the nearest `tailwind-typed.json`
//! (or `tw-manifest.json`) in the crate's directory or its parents decides
//! which, unless `$TAILWIND_TYPED_MANIFEST` names one. A `tailwind-typed.json`
//! that is a link to several projects (`{ "project": ["../shop", "../admin"] }`,
//! for a crate that several apps compile) makes the macro check against each.

use std::borrow::Cow;
use std::fmt;

use __private::Key;

pub use tailwind_typed_macros::{tw, tw_fmt, tw_px, tw_rem, TwVariant};

/// A class list checked by `tw!` or `#[derive(TwVariant)]`. Only the macros
/// create one, so holding a `Tw` means the classes passed the check.
// Derived, so that a `Tw` const can be a `match` pattern. The macros write the
// keys in the order of the classes, so equal classes are equal.
#[derive(Clone, Copy, PartialEq, Eq, Hash)]
pub struct Tw {
    classes: &'static str,
    keys: &'static [Key],
}

impl Tw {
    #[doc(hidden)]
    pub const fn __new(classes: &'static str, keys: &'static [Key]) -> Self {
        Tw { classes, keys }
    }

    /// The classes, whitespace collapsed.
    pub const fn as_str(&self) -> &'static str {
        self.classes
    }

    #[doc(hidden)]
    pub const fn __tw_str(&self) -> &'static str {
        self.classes
    }

    #[doc(hidden)]
    pub const fn __tw_keys(&self) -> &'static [Key] {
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

/// A class list assembled by `tw_fmt!`: an owned string whose parts were all
/// checked (or explicitly [`unchecked`]), separated by single spaces as in a
/// [`Tw`] (empty parts add nothing). It is itself a `tw_fmt!` placeholder,
/// so helpers can return one and callers can compose it further.
#[derive(Clone, Default)]
pub struct TwString {
    classes: Cow<'static, str>,
    /// Conflict keys of every part (for the debug-build runtime check when composed).
    keys: Cow<'static, [Key]>,
}

impl TwString {
    /// The classes.
    pub fn as_str(&self) -> &str {
        &self.classes
    }
}

impl std::ops::Deref for TwString {
    type Target = str;
    fn deref(&self) -> &str {
        &self.classes
    }
}

impl fmt::Display for TwString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.classes)
    }
}

impl fmt::Debug for TwString {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "tw_fmt!({:?})", self.classes)
    }
}

impl AsRef<str> for TwString {
    fn as_ref(&self) -> &str {
        &self.classes
    }
}

impl From<TwString> for String {
    fn from(t: TwString) -> String {
        t.classes.into_owned()
    }
}

/// Borrows the `Tw`'s static string: no allocation.
impl From<Tw> for TwString {
    fn from(t: Tw) -> TwString {
        TwString { classes: Cow::Borrowed(t.classes), keys: Cow::Borrowed(t.keys) }
    }
}

impl PartialEq for TwString {
    fn eq(&self, other: &TwString) -> bool {
        self.classes == other.classes
    }
}

impl Eq for TwString {}

impl std::hash::Hash for TwString {
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        self.classes.hash(state)
    }
}

impl PartialEq<str> for TwString {
    fn eq(&self, other: &str) -> bool {
        self.classes == other
    }
}

impl PartialEq<&str> for TwString {
    fn eq(&self, other: &&str) -> bool {
        self.classes == *other
    }
}

impl PartialEq<String> for TwString {
    fn eq(&self, other: &String) -> bool {
        self.classes == *other
    }
}

impl PartialEq<String> for Tw {
    fn eq(&self, other: &String) -> bool {
        self.classes == other
    }
}

/// `"flex" == tw!("flex")`, the reverse of `Tw == &str` (and the same for
/// `str`, `String` and `TwString`).
macro_rules! reverse_eq {
    ($($lhs:ty => $rhs:ty),* $(,)?) => {$(
        impl PartialEq<$rhs> for $lhs {
            fn eq(&self, other: &$rhs) -> bool {
                other == self
            }
        }
    )*};
}

reverse_eq!(
    str => Tw, &str => Tw, String => Tw,
    str => TwString, &str => TwString, String => TwString,
);

/// A checked class list: what a `tw_fmt!` placeholder accepts.
///
/// Implement it for your own types to compute classes from their data. The
/// classes stay checked, because only the macros (and [`unchecked`]) create a
/// [`TwString`]:
///
/// ```
/// # use tailwind_typed::{tw_fmt, TwClasses, TwString, TwVariant};
/// # #[derive(TwVariant)]
/// # enum Size { #[tw("size-4")] Small }
/// struct Button { size: Size, full: bool }
///
/// impl TwClasses for Button {
///     fn tw(&self) -> TwString {
///         tw_fmt!("inline-flex {self.size} {}", self.full.then_some("w-full"))
///     }
/// }
///
/// let button = Button { size: Size::Small, full: true };
/// assert_eq!(tw_fmt!("{button} mt-2"), "inline-flex size-4 w-full mt-2"); // a placeholder
/// assert_eq!(button.tw(), "inline-flex size-4 w-full"); // rsx! { button { class: button.tw() } }
/// ```
///
/// Conflicts between such a value and the rest of a `tw_fmt!` depend on its
/// data, so they are checked at runtime (debug builds).
///
/// The macros expand to `#[doc(hidden)]` items (`Tw::__new`, `__private`).
/// They are not API: calling them directly bypasses the checks.
///
/// Don't write `{self}` in your own `tw()`: it calls `tw()` again, forever.
#[diagnostic::on_unimplemented(
    message = "`{Self}` is not a checked class list",
    label = "a tw_fmt! placeholder must be a checked class list",
    note = "use a string literal, tw!(\"…\"), a #[derive(TwVariant)] enum, a TwString from tw_fmt!, \
            an Option of those, or tailwind_typed::unchecked(…) for a class string built elsewhere; \
            or implement TwClasses for your type"
)]
pub trait TwClasses {
    /// Conflict keys of every value this type can hold, if the type alone
    /// determines them (`TwVariant` enums). Checked when `tw_fmt!` is built.
    #[doc(hidden)]
    const __TW_ALTS: Option<&'static [&'static [Key]]> = None;

    /// The classes.
    fn tw(&self) -> TwString;

    /// The classes and their conflict keys, borrowed where the value holds
    /// them. Only this crate can override it (`Seal` can't be named outside),
    /// so what `tw_fmt!` reads is always what `tw()` returns.
    #[doc(hidden)]
    fn __tw_part(&self, _: sealed::Seal) -> (Cow<'_, str>, Cow<'_, [Key]>) {
        let TwString { classes, keys } = self.tw();
        (classes, keys)
    }
}

mod sealed {
    #[derive(Clone, Copy)]
    pub struct Seal;
}
use sealed::Seal;

impl TwClasses for Tw {
    fn tw(&self) -> TwString {
        TwString::from(*self)
    }
}

impl TwClasses for TwString {
    fn tw(&self) -> TwString {
        self.clone()
    }
    fn __tw_part(&self, _: Seal) -> (Cow<'_, str>, Cow<'_, [Key]>) {
        (Cow::Borrowed(&self.classes), Cow::Borrowed(&self.keys))
    }
}

impl<T: TwClasses + ?Sized> TwClasses for &T {
    const __TW_ALTS: Option<&'static [&'static [Key]]> = T::__TW_ALTS;
    fn tw(&self) -> TwString {
        (**self).tw()
    }
    fn __tw_part(&self, seal: Seal) -> (Cow<'_, str>, Cow<'_, [Key]>) {
        (**self).__tw_part(seal)
    }
}

/// `None` contributes no classes: `tw_fmt!("{BASE} {}", full.then_some(W_FULL))`.
impl<T: TwClasses> TwClasses for Option<T> {
    const __TW_ALTS: Option<&'static [&'static [Key]]> = T::__TW_ALTS;
    fn tw(&self) -> TwString {
        self.as_ref().map_or_else(TwString::default, T::tw)
    }
    fn __tw_part(&self, seal: Seal) -> (Cow<'_, str>, Cow<'_, [Key]>) {
        self.as_ref().map_or((Cow::Borrowed(""), Cow::Borrowed(&[])), |t| t.__tw_part(seal))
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

impl TwClasses for Unchecked<'_> {
    fn tw(&self) -> TwString {
        TwString { classes: Cow::Owned(self.0.to_owned()), keys: Cow::Borrowed(&[]) }
    }
    fn __tw_part(&self, _: Seal) -> (Cow<'_, str>, Cow<'_, [Key]>) {
        (Cow::Borrowed(self.0), Cow::Borrowed(&[]))
    }
}

#[cfg(feature = "dioxus")]
impl dioxus_core::IntoAttributeValue for Tw {
    fn into_value(self) -> dioxus_core::AttributeValue {
        dioxus_core::AttributeValue::Text(self.classes.to_string())
    }
}

#[cfg(feature = "dioxus")]
impl dioxus_core::IntoAttributeValue for TwString {
    fn into_value(self) -> dioxus_core::AttributeValue {
        dioxus_core::AttributeValue::Text(self.classes.into_owned())
    }
}

/// Used by the macro expansions. Not public API.
#[doc(hidden)]
pub mod __private {
    pub use crate::TwClasses;
    use crate::TwString;
    pub use std::borrow::Cow;

    /// One class's identity for conflict checks: (conflict key, class id).
    /// The conflict key hashes the variant context, `!` and the properties the
    /// class sets; the class id hashes the class itself.
    pub type Key = (u64, u64);

    /// A `tw_fmt!` part's classes and conflict keys.
    pub fn part<T: TwClasses + ?Sized>(t: &T) -> (Cow<'_, str>, Cow<'_, [Key]>) {
        t.__tw_part(crate::Seal)
    }

    /// Ends a `tw_fmt!` in release builds: joins `pieces` (literal text and
    /// parts, in order) as `tw!` does: classes separated by single spaces.
    pub fn concat(pieces: &[&str]) -> TwString {
        TwString { classes: Cow::Owned(join_classes(pieces)), keys: Cow::Borrowed(&[]) }
    }

    /// The classes in `pieces`, in order, separated by single spaces.
    fn join_classes(pieces: &[&str]) -> String {
        let mut out = String::with_capacity(pieces.iter().map(|p| p.len() + 1).sum());
        for class in pieces.iter().flat_map(|p| p.split_whitespace()) {
            if !out.is_empty() {
                out.push(' ');
            }
            out.push_str(class);
        }
        out
    }

    /// Ends a `tw_fmt!` in debug builds: joins `pieces` like [`concat`], checks
    /// the parts against the literal classes and each other by their runtime
    /// values (parts the compiler couldn't see, like a `let` or a method call),
    /// and keeps the keys so a composed `TwString` is checked too.
    /// `literal`: (class, key, reason); `parts`: (label, classes, keys, source),
    /// where placeholders with the same source (`{0} … {0}`) repeat it on purpose.
    #[track_caller]
    pub fn finish(pieces: &[&str], literal: &[(&str, Key, &str)], parts: &[(&str, &str, &[Key], usize)]) -> TwString {
        for (i, &(label, value, keys, src)) in parts.iter().enumerate() {
            if let Some(&(class, _, reason)) = literal.iter().find(|l| any_conflict(keys, l.1)) {
                panic!("tw_fmt!: `{class}` conflicts with a class in `{{{label}}}` (`{value}`): {reason}");
            }
            for &(other, other_value, other_keys, other_src) in &parts[i + 1..] {
                if src != other_src && keys.iter().any(|&k| any_conflict(other_keys, k)) {
                    panic!(
                        "tw_fmt!: `{{{label}}}` (`{value}`) and `{{{other}}}` (`{other_value}`) contain classes \
                         that set the same properties; which one wins depends on stylesheet order"
                    );
                }
            }
        }
        let mut keys: Vec<Key> = literal.iter().map(|l| l.1).collect();
        for (_, _, k, _) in parts {
            keys.extend_from_slice(k);
        }
        TwString { classes: Cow::Owned(join_classes(pieces)), keys: Cow::Owned(keys) }
    }

    /// Length of `parts` joined by single spaces, empty parts skipped.
    pub const fn joined_len(parts: &[&str]) -> usize {
        let (mut len, mut any, mut i) = (0, false, 0);
        while i < parts.len() {
            if !parts[i].is_empty() {
                if any {
                    len += 1;
                }
                len += parts[i].len();
                any = true;
            }
            i += 1;
        }
        len
    }

    /// `parts` joined by single spaces, empty parts skipped (`N` = [`joined_len`]).
    pub const fn join<const N: usize>(parts: &[&str]) -> [u8; N] {
        let mut out = [0u8; N];
        let (mut at, mut i) = (0, 0);
        while i < parts.len() {
            let p = parts[i].as_bytes();
            if !p.is_empty() {
                if at > 0 {
                    out[at] = b' ';
                    at += 1;
                }
                let mut j = 0;
                while j < p.len() {
                    out[at] = p[j];
                    at += 1;
                    j += 1;
                }
            }
            i += 1;
        }
        out
    }

    /// Joined class strings are whole `&str`s and spaces: valid UTF-8.
    pub const fn utf8(bytes: &[u8]) -> &str {
        match core::str::from_utf8(bytes) {
            Ok(s) => s,
            Err(_) => panic!("joined classes are UTF-8"),
        }
    }

    pub const fn keys_len(sets: &[&[Key]]) -> usize {
        let (mut len, mut i) = (0, 0);
        while i < sets.len() {
            len += sets[i].len();
            i += 1;
        }
        len
    }

    pub const fn join_keys<const N: usize>(sets: &[&[Key]]) -> [Key; N] {
        let mut out = [(0, 0); N];
        let (mut at, mut i) = (0, 0);
        while i < sets.len() {
            let mut j = 0;
            while j < sets[i].len() {
                out[at] = sets[i][j];
                at += 1;
                j += 1;
            }
            i += 1;
        }
        out
    }

    /// The types whose `const`s the macros read by value (they have `__tw_keys`).
    #[diagnostic::on_unimplemented(
        message = "a `{Self}` const can't be a placeholder by name",
        label = "an UPPER_CASE placeholder is read as a `Tw` or `TwVariant` const",
        note = "bind it to a lowercase name first: `let primary = PRIMARY;`, then `{{primary}}`"
    )]
    pub trait TwConst {}

    impl TwConst for crate::Tw {}

    /// Requires a `TwConst`, for a clear error on other consts.
    pub const fn const_part<T: TwConst>(_: &T) {}

    /// A type's alternatives, `&[]` when the type doesn't determine them.
    pub const fn alts(a: Option<&'static [&'static [Key]]>) -> &'static [&'static [Key]] {
        match a {
            Some(a) => a,
            None => &[],
        }
    }

    /// Two classes conflict when they set the same properties in the same
    /// variant context (equal conflict keys) and are different classes: the
    /// same class in two parts (`flex` and `flex`) is no conflict.
    const fn conflicts(a: Key, b: Key) -> bool {
        a.0 == b.0 && a.1 != b.1
    }

    /// Does one of `keys` conflict with `key`?
    const fn any_conflict(keys: &[Key], key: Key) -> bool {
        let mut i = 0;
        while i < keys.len() {
            if conflicts(keys[i], key) {
                return true;
            }
            i += 1;
        }
        false
    }

    /// Index of the first of `keys` that conflicts with a class of some alternative.
    pub const fn first_hit(alts: &[&[Key]], keys: &[Key]) -> Option<usize> {
        let mut k = 0;
        while k < keys.len() {
            let mut a = 0;
            while a < alts.len() {
                if any_conflict(alts[a], keys[k]) {
                    return Some(k);
                }
                a += 1;
            }
            k += 1;
        }
        None
    }

    /// Can a value of one part conflict with a value of the other?
    pub const fn intersect(a: &[&[Key]], b: &[&[Key]]) -> bool {
        let mut i = 0;
        while i < a.len() {
            if first_hit(b, a[i]).is_some() {
                return true;
            }
            i += 1;
        }
        false
    }
}

/// What the macros expand to runs in `const` items and blocks: the compiler
/// evaluates it, so a test of the macros can't show which of its lines ran.
/// Here the same functions run as ordinary code.
#[cfg(test)]
mod tests {
    use super::__private::*;

    /// Two classes that set the same properties, and one that sets others.
    const P2: Key = (1, 10);
    const P4: Key = (1, 11);
    const FLEX: Key = (2, 20);

    #[test]
    fn joins_parts_with_single_spaces() {
        let join = |parts: &[&str]| {
            let bytes: Vec<u8> = match joined_len(parts) {
                0 => join::<0>(parts).to_vec(),
                3 => join::<3>(parts).to_vec(),
                8 => join::<8>(parts).to_vec(),
                9 => join::<9>(parts).to_vec(),
                n => panic!("a length the test doesn't expect: {n}"),
            };
            utf8(&bytes).to_string()
        };
        assert_eq!(join(&[]), "");
        assert_eq!(join(&["", ""]), "");
        assert_eq!(join(&["p-2"]), "p-2");
        assert_eq!(join(&["", "p-2", ""]), "p-2");
        // Empty parts (a run between two placeholders) add no space.
        assert_eq!(join(&["flex", "", "p-2", ""]), "flex p-2");
        assert_eq!(join(&["é", "", "p-4 ü"]), "é p-4 ü");
    }

    #[test]
    #[should_panic(expected = "joined classes are UTF-8")]
    fn joined_bytes_are_utf8() {
        utf8(&[0xff]);
    }

    #[test]
    fn joins_key_sets_in_order() {
        let sets: &[&[Key]] = &[&[P2, FLEX], &[], &[P4]];
        assert_eq!(keys_len(sets), 3);
        assert_eq!(join_keys::<3>(sets), [P2, FLEX, P4]);
        assert_eq!(keys_len(&[]), 0);
        assert_eq!(join_keys::<0>(&[]), []);
    }

    #[test]
    fn a_type_without_alternatives_has_none() {
        const ALTS: &[&[Key]] = &[&[P2], &[P4]];
        assert_eq!(alts(Some(ALTS)), ALTS);
        assert!(alts(None).is_empty());
    }

    #[test]
    fn the_first_class_that_conflicts_is_found() {
        // The same properties in another class conflict; the same class doesn't.
        assert_eq!(first_hit(&[&[P2]], &[FLEX, P4]), Some(1));
        assert_eq!(first_hit(&[&[FLEX], &[P4]], &[P2]), Some(0));
        assert_eq!(first_hit(&[&[P2]], &[P2, FLEX]), None);
        assert_eq!(first_hit(&[], &[P2]), None);
        assert_eq!(first_hit(&[&[P2]], &[]), None);
    }

    #[test]
    fn two_parts_conflict_when_any_of_their_values_do() {
        let size: &[&[Key]] = &[&[P2], &[FLEX]];
        assert!(intersect(size, &[&[P4]]));
        assert!(intersect(&[&[P4]], size));
        assert!(!intersect(size, &[&[P2]]), "the same class");
        assert!(!intersect(size, &[]) && !intersect(&[], size));
    }

    /// A release build ends a `tw_fmt!` with `concat`, a debug build with
    /// `finish`: the same classes either way.
    #[test]
    fn release_and_debug_builds_join_alike() {
        let pieces: &[&str] = &["p-2  ", " flex\n", "", "  mt-2"];
        let literal = [("p-2", P2, "both set `padding`"), ("mt-2", (3, 30), "both set `margin-top`")];
        let debug = finish(pieces, &literal, &[("x", "flex", &[FLEX], 0)]);
        let release = concat(pieces);
        assert_eq!(debug, "p-2 flex mt-2");
        assert_eq!(release, debug);
        // Only a debug build keeps the keys, for the check when it is composed.
        assert_eq!(&*debug.keys, [P2, (3, 30), FLEX]);
        assert!(release.keys.is_empty());
        assert_eq!(concat(&[]), "");
    }

    #[test]
    #[should_panic(expected = "tw_fmt!: `p-2` conflicts with a class in `{x}` (`p-4`): both set `padding`")]
    fn a_part_that_conflicts_with_the_literal_panics() {
        finish(&["p-2 ", "p-4"], &[("p-2", P2, "both set `padding`")], &[("x", "p-4", &[P4], 0)]);
    }

    #[test]
    #[should_panic(expected = "`{a}` (`p-2`) and `{b}` (`p-4`) contain classes that set the same properties")]
    fn two_parts_that_conflict_panic() {
        finish(&["p-2", " ", "p-4"], &[], &[("a", "p-2", &[P2], 0), ("b", "p-4", &[P4], 1)]);
    }

    /// `{0} … {0}`: one argument written twice repeats it on purpose.
    #[test]
    fn a_part_does_not_conflict_with_itself() {
        let twice = finish(&["p-2", " ", "p-2"], &[], &[("0", "p-2", &[P2, P4], 0), ("0", "p-2", &[P2, P4], 0)]);
        assert_eq!(twice, "p-2 p-2");
    }
}
