//! An arbitrary value that a named class of the same root sets:
//! `tracking-[0.0125rem]` where `tracking-1` is `0.0125rem`.

use crate::check::{arbitrary_parts, check, resolve};
use crate::Manifest;

/// A decimal number and its unit, exact: `0.0125rem` is `125 × 10⁻⁴ rem`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Quantity<'a> {
    mantissa: i128,
    /// Decimals, without trailing zeros: `1.50` has 1. So each value has one
    /// form, and `==` compares values (`1rem` is `1.0rem`).
    scale: u32,
    unit: &'a str,
}

/// Digits a number may have, so that every product below fits an `i128`.
const MAX_DIGITS: usize = 18;

impl<'a> Quantity<'a> {
    /// `0.0125rem`, `-.5px`, `500`: a number in px, rem or em, or none. The
    /// unit as written, so `1REM` is no quantity (and no match).
    fn parse(s: &'a str) -> Option<Self> {
        let unit_at = s.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(s.len());
        let (number, unit) = s.split_at(unit_at);
        if !["", "px", "rem", "em"].contains(&unit) {
            return None;
        }
        let (negative, number) = number.strip_prefix('-').map_or((false, number), |n| (true, n));
        let (int, frac) = number.split_once('.').unwrap_or((number, ""));
        let frac = frac.trim_end_matches('0');
        let digits = format!("{int}{frac}");
        if digits.is_empty() || digits.len() > MAX_DIGITS || !digits.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let mantissa: i128 = digits.parse().ok()?;
        Some(Quantity { mantissa: if negative { -mantissa } else { mantissa }, scale: frac.len() as u32, unit })
    }

    /// The mantissa at `scale` (no smaller than its own).
    fn at(self, scale: u32) -> i128 {
        self.mantissa * 10i128.pow(scale - self.scale)
    }

    /// Whether the two differ only by rounding: by at most half a unit of the
    /// last decimal of the less precise one, which has 3 or more
    /// (`0.013` and `0.0125`, `0.8888` and `0.88875`; not `1` and `1.1`).
    fn rounds_to(self, other: Self) -> bool {
        let decimals = self.scale.min(other.scale);
        let scale = self.scale.max(other.scale);
        let diff = (self.at(scale) - other.at(scale)).abs();
        self.unit == other.unit && decimals >= 3 && 2 * diff * 10i128.pow(decimals) <= 10i128.pow(scale)
    }

    /// `self / step` as a number with at most 4 decimals (`1rem / 0.25rem` is
    /// `4`), if it is one.
    fn multiple_of(self, step: Self) -> Option<String> {
        if self.unit != step.unit || self.mantissa < 0 || step.mantissa <= 0 {
            return None;
        }
        let scale = self.scale.max(step.scale);
        let (num, den) = (self.at(scale), step.at(scale));
        (0..=4).find_map(|decimals| {
            let scaled = num * 10i128.pow(decimals);
            (scaled % den == 0).then(|| {
                let n = (scaled / den).to_string();
                let d = decimals as usize;
                if d == 0 {
                    return n;
                }
                let n = format!("{n:0>width$}", width = d + 1);
                let (int, frac) = n.split_at(n.len() - d);
                // The fewest decimals that divide: `frac` doesn't end in 0.
                format!("{int}.{frac}")
            })
        })
    }
}

/// `tracking-[0.0125rem]` when `tracking-1` sets the same: the theme has a
/// name for the value. Also when the two differ only by rounding
/// (`tracking-[0.013rem]`), a copy of the token that has drifted from it.
/// Only a class of the same root, that sets the same properties and passes
/// every check (no legacy collision, not banned).
/// The message, and the class to write when there is one.
pub(crate) fn arbitrary_is_named(m: &Manifest, utility: &str) -> Option<(String, Option<String>)> {
    let named = named_classes(m, utility)?;
    let list = named.classes.iter().map(|c| format!("`{c}`")).collect::<Vec<_>>().join(" or ");
    let message = match named.rounded_from {
        None => format!("`{utility}` is {list}; write that"),
        Some(near) => format!("`{utility}` differs from {list} (`{near}`) only by rounding; write {list}"),
    };
    let fix = match &named.classes[..] {
        [class] => Some(class.clone()),
        _ => None,
    };
    Some((message, fix))
}

/// The classes to write for an arbitrary value that a named class sets (see
/// the check's error): at most 3, the utility's modifier kept.
#[derive(Debug)]
struct Named {
    classes: Vec<String>,
    /// The classes' value, when the utility's differs from it by rounding.
    rounded_from: Option<String>,
}

/// The classes `utility` (`tracking-[0.0125rem]`, no variants) is to be
/// written as: `tracking-1`. `None` when no named class sets its value.
fn named_classes(m: &Manifest, utility: &str) -> Option<Named> {
    let (root, value, modifier) = arbitrary_parts(utility)?;
    let entry = m.canonical.get(root)?;
    let want = Quantity::parse(value)?;
    let props = resolve(m, utility).ok()?;
    // The class with the utility's modifier, if it sets what the utility does.
    let fits = |class: &str| {
        let class = format!("{class}{modifier}");
        (resolve(m, &class).ok().as_ref() == Some(&props) && check(m, &class).is_empty()).then_some(class)
    };

    // `h-13` from the step, unless the manifest lists it with a value of its
    // own (`--spacing-18: 4.75rem` makes `h-18` no multiple).
    let listed = |class: &str| entry.values.values().flatten().any(|c| c == class);
    let step = entry.step.as_deref().and_then(Quantity::parse);
    let mut same: Vec<String> = step
        .and_then(|step| want.multiple_of(step))
        .map(|n| format!("{root}-{n}"))
        .filter(|class| !listed(class))
        .and_then(|class| fits(&class))
        .into_iter()
        .collect();
    let mut rounded: Vec<String> = Vec::new();
    // The value of the first class in `rounded`.
    let mut near: Option<&str> = None;
    for (written, classes) in &entry.values {
        let Some(have) = Quantity::parse(written) else { continue };
        let (exact, close) = (have == want, have.rounds_to(want));
        // Rounding: the classes of one value, the one the message names.
        if !exact && (!close || near.is_some_and(|n| n != written)) {
            continue;
        }
        for class in classes.iter().filter_map(|c| fits(c)) {
            if exact {
                // `h-4` is listed and a multiple of the step too.
                if !same.contains(&class) {
                    same.push(class);
                }
            } else {
                near.get_or_insert(written);
                rounded.push(class);
            }
        }
    }
    if !same.is_empty() {
        same.truncate(3);
        return Some(Named { classes: same, rounded_from: None });
    }
    let near = near?;
    rounded.truncate(3);
    Some(Named { classes: rounded, rounded_from: Some(near.to_string()) })
}

#[cfg(test)]
mod tests {
    use super::Quantity;

    fn q(s: &str) -> Quantity<'_> {
        Quantity::parse(s).unwrap_or_else(|| panic!("{s} is a quantity"))
    }

    #[test]
    fn parse() {
        assert_eq!(q("0.0125rem"), Quantity { mantissa: 125, scale: 4, unit: "rem" });
        assert_eq!(q("1.50px"), Quantity { mantissa: 15, scale: 1, unit: "px" });
        assert_eq!(q("-.5em"), Quantity { mantissa: -5, scale: 1, unit: "em" });
        assert_eq!(q("500"), Quantity { mantissa: 500, scale: 0, unit: "" });
        for no in ["", "rem", ".", "1REM", "50%", "1e3", "1.2.3rem", "calc(1rem)", "1_rem", "1234567890123456789"] {
            assert_eq!(Quantity::parse(no), None, "{no}");
        }
    }

    #[test]
    fn one_form_per_value() {
        assert_eq!(q("1rem"), q("1.0rem"));
        assert_eq!(q("0.0125rem"), q("0.01250rem"));
        assert_eq!(q("0.5rem"), q("00.5rem"));
        assert_eq!(q("0"), q("-0"));
        assert_ne!(q("0.2px"), q("0.0125rem"), "no px↔rem");
        assert_ne!(q("1rem"), q("1.1rem"));
    }

    #[test]
    fn rounds_to() {
        for (a, b) in [("0.013rem", "0.0125rem"), ("0.889rem", "0.8888rem"), ("0.88875rem", "0.8888rem")] {
            assert!(q(a).rounds_to(q(b)) && q(b).rounds_to(q(a)), "{a} {b}");
        }
        for (a, b) in [("1rem", "1.1rem"), ("0.12rem", "0.125rem"), ("0.014rem", "0.0125rem"), ("0.889px", "0.8888rem")]
        {
            assert!(!q(a).rounds_to(q(b)), "{a} {b}");
        }
    }

    #[test]
    fn multiple_of() {
        let step = q("0.25rem");
        assert_eq!(q("1rem").multiple_of(step).as_deref(), Some("4"));
        assert_eq!(q("3.3125rem").multiple_of(step).as_deref(), Some("13.25"));
        assert_eq!(q("0.125rem").multiple_of(step).as_deref(), Some("0.5"));
        assert_eq!(q("0rem").multiple_of(step).as_deref(), Some("0"));
        assert_eq!(q("0.1rem").multiple_of(step).as_deref(), Some("0.4"));
        assert_eq!(q("0.0001rem").multiple_of(step).as_deref(), Some("0.0004"));
        assert_eq!(q("0.00001rem").multiple_of(step), None);
        assert_eq!(q("16px").multiple_of(step), None);
        assert_eq!(q("-1rem").multiple_of(step), None);
    }
}
