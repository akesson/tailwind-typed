//! What `tw_px!` and `tw_rem!` ask the manifest: a custom property's length.

use crate::check::{pattern_matches, undefined_var};
use crate::Manifest;

/// The px of one rem: the browsers' default font size of the root element.
pub const REM_PX: f64 = 16.0;

/// A name as the manifest has it: without the `\` of CSS (`--spacing-0\.5`
/// is `--spacing-0.5`).
fn unescaped(name: &str) -> String {
    let mut out = String::new();
    let mut chars = name.chars();
    while let Some(c) = chars.next() {
        out.push(if c == '\\' { chars.next().unwrap_or(c) } else { c });
    }
    out
}

/// The value that the custom property `name` has on every element, as the
/// manifest knows at build time. `Err` says why it has none.
fn one_value<'a>(
    m: &'a Manifest,
    name: &str,
    overridden: &std::collections::HashSet<String>,
) -> Result<&'a str, String> {
    // The name as the manifest has it (`--spacing-0.5`), or as CSS writes it (`--spacing-0\.5`).
    let unescaped = unescaped(name);
    let found = m.vars.get_key_value(name).or_else(|| m.vars.get_key_value(&unescaped));
    let name = found.map_or(name, |(key, _)| key);
    // Set where the manifest doesn't see it, whatever the CSS starts it with.
    if m.extra_vars.iter().any(|p| pattern_matches(p, name)) {
        return Err(format!("`{name}` is set outside CSS (\"extra_vars\"), so its value is not known at build time"));
    }
    let Some((_, value)) = found else {
        return Err(if !name.starts_with("--") {
            format!("`{name}` is not a custom property: its name starts with `--`")
        } else if name.starts_with("--tw-") {
            format!("`{name}` is a property of Tailwind's own (`--tw-`), which utilities set on elements: it has no one value")
        } else {
            undefined_var(m, name)
        });
    };
    let Some(value) = value else {
        return Err(format!("`{name}` is defined on some elements only, so it has no one value"));
    };
    if overridden.contains(name) {
        return Err(format!(
            "`{name}` is `{value}`, but has another value somewhere (under a selector, in a media query or in a \
             later rule), so it has no one value"
        ));
    }
    Ok(value)
}

/// A custom property's length in px: `--space-400: 1rem` is `16.0`. Follows
/// `var(--other)`; a rem is [`REM_PX`]. `Err` says why there is none.
pub fn var_px(m: &Manifest, name: &str) -> Result<f64, String> {
    let Some(overridden) = &m.vars_overridden else {
        return Err("tw-manifest.json doesn't say which custom properties have another value somewhere (it is of an \
                    earlier cargo-tw): regenerate it with `cargo tw manifest`"
            .into());
    };
    let own = one_value(m, name, overridden)?;
    let mut value = own;
    // `var(--other)`, also with a fallback, which is not used: the variable
    // may be set where the manifest doesn't see it.
    let link = |value: &'_ str| -> Option<(String, bool)> {
        let inner = value.trim().strip_prefix("var(")?.strip_suffix(')')?;
        let (next, fallback) = inner.split_once(',').map_or((inner, false), |(next, _)| (next, true));
        // Not `var(--a) var(--b)`: that is no length.
        (!next.contains(['(', ')'])).then(|| (next.trim().to_string(), fallback))
    };
    let mut links = 0;
    while let Some((next, fallback)) = link(value) {
        links += 1;
        let no_value = |why: &str| {
            let fallback =
                if fallback { " (its fallback is not used: the variable may be set at runtime)" } else { "" };
            format!("`{name}` is `{own}`{fallback}: {why}")
        };
        if links > 10 {
            return Err(no_value("that leads back to itself, or through more than 10 variables"));
        }
        value = one_value(m, &next, overridden).map_err(|why| no_value(&why))?;
    }
    let via = if value == own { String::new() } else { format!(" (`{own}`)") };
    let value = value.trim();
    // Units in any case (`16PX`), and a zero in any spelling without one (`0.0`, `-0`).
    let lower = value.to_ascii_lowercase();
    let number = |unit: &str| lower.strip_suffix(unit).and_then(|n| n.parse::<f64>().ok());
    let px = number("rem").map(|n| n * REM_PX).or_else(|| number("px")).or_else(|| number("").filter(|n| *n == 0.0));
    // Finite as px: `1e308rem` is a number, 16 times it is none.
    px.filter(|px| px.is_finite()).ok_or_else(|| format!("`{name}`{via} is `{value}`, not a length in px or rem"))
}

/// [`var_px`] in every project a crate belongs to (`projects`: a name for
/// messages, and the manifest; at least one): they must agree.
pub fn var_px_in(projects: &[(&str, &Manifest)], name: &str) -> Result<f64, String> {
    let all: Vec<Result<f64, String>> = projects.iter().map(|(_, m)| var_px(m, name)).collect();
    if all.iter().all(|r| *r == all[0]) {
        return all[0].clone();
    }
    let each: Vec<String> = all
        .iter()
        .zip(projects)
        .map(|(r, (project, _))| match r {
            Ok(px) => format!("{px}px in the project of {project}"),
            Err(e) => format!("{e} (in the project of {project})"),
        })
        .collect();
    Err(format!("`{name}` is not the same in every project of this crate: {}", each.join("; ")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest() -> Manifest {
        let json =
            std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixture/tw-manifest.json")).unwrap();
        Manifest::from_json(&json).unwrap()
    }

    /// The fixture's manifest with `--x: value` (and more of the kind).
    fn with(vars: &[(&str, &str)]) -> Manifest {
        let mut m = manifest();
        m.vars.extend(vars.iter().map(|(name, value)| (name.to_string(), Some(value.to_string()))));
        m
    }

    #[test]
    fn a_length_in_px() {
        let m = manifest();
        assert_eq!(var_px(&m, "--space-100"), Ok(4.0));
        assert_eq!(var_px(&m, "--text-sm"), Ok(14.0));
        for (value, px) in [
            ("12px", 12.0),
            ("-0.5rem", -8.0),
            (".25rem", 4.0),
            ("1e1px", 10.0),
            // A unit in any case, a zero without one in any spelling.
            ("16PX", 16.0),
            ("1Rem", 16.0),
            ("0", 0.0),
            ("0.0", 0.0),
            ("-0", 0.0),
            // What `var()` leads to; a fallback is not looked at.
            ("var(--space-200)", 8.0),
            ("var( --space-200 , 1rem)", 8.0),
            ("var(--y)", 4.0),
        ] {
            let m = with(&[("--x", value), ("--y", "var(--space-100)")]);
            assert_eq!(var_px(&m, "--x"), Ok(px), "{value}");
        }
        // A name with a character that CSS escapes, as the manifest has it and
        // as CSS writes it, also where a `var()` names it.
        let m = with(&[("--spacing-0.5", "var(--space-100)"), ("--x", r"var(--spacing-0\.5)")]);
        assert_eq!(var_px(&m, "--spacing-0.5"), Ok(4.0));
        assert_eq!(var_px(&m, r"--spacing-0\.5"), Ok(4.0));
        assert_eq!(var_px(&m, "--x"), Ok(4.0));
        // A stylesheet's name is in the manifest with its `\`.
        let m = with(&[(r"--legacy\.x", "2px")]);
        assert_eq!(var_px(&m, r"--legacy\.x"), Ok(2.0));
    }

    #[test]
    fn what_has_no_length() {
        let mut m = with(&[
            ("--loop", "var(--loop)"),
            ("--percent", "50%"),
            ("--number", "16"),
            ("--em", "2em"),
            ("--inf", "infpx"),
            ("--huge", "1e308rem"),
            ("--two", "var(--space-100) var(--space-200)"),
            ("--calc", "calc(var(--space-100) * 2)"),
            ("--to-nope", "var(--nope, 1rem)"),
            ("--to-size", "var(--size)"),
            ("--to-inline", "var(--inline-width)"),
            ("--to-gutter", "var(--y)"),
            ("--y", "var(--gutter)"),
            // Set outside CSS, though the CSS starts it with a value.
            ("--inline-gap", "1rem"),
        ]);
        for (name, why) in [
            ("--spcae-100", "undefined CSS variable `--spcae-100`; did you mean `--space-100`?"),
            ("space-100", "`space-100` is not a custom property: its name starts with `--`"),
            (
                "--tw-space-x",
                "`--tw-space-x` is a property of Tailwind's own (`--tw-`), which utilities set on elements: it has no \
                 one value",
            ),
            (
                "--inline-width",
                "`--inline-width` is set outside CSS (\"extra_vars\"), so its value is not known at build time",
            ),
            ("--inline-gap", "`--inline-gap` is set outside CSS (\"extra_vars\"), so its value is not known at build time"),
            ("--size", "`--size` is defined on some elements only, so it has no one value"),
            (
                "--gutter",
                "`--gutter` is `1rem`, but has another value somewhere (under a selector, in a media query or in a later \
                 rule), so it has no one value",
            ),
            ("--text-brand", "`--text-brand` (`var(--success-200)`) is `#caedd5`, not a length in px or rem"),
            ("--text-sm--line-height", "`--text-sm--line-height` is `calc(1.25 / 0.875)`, not a length in px or rem"),
            ("--percent", "`--percent` is `50%`, not a length in px or rem"),
            ("--number", "`--number` is `16`, not a length in px or rem"),
            ("--em", "`--em` is `2em`, not a length in px or rem"),
            ("--inf", "`--inf` is `infpx`, not a length in px or rem"),
            ("--huge", "`--huge` is `1e308rem`, not a length in px or rem"),
            ("--two", "`--two` is `var(--space-100) var(--space-200)`, not a length in px or rem"),
            ("--calc", "`--calc` is `calc(var(--space-100) * 2)`, not a length in px or rem"),
            // What a `var()` leads to has none.
            ("--loop", "`--loop` is `var(--loop)`: that leads back to itself, or through more than 10 variables"),
            (
                "--to-nope",
                "`--to-nope` is `var(--nope, 1rem)` (its fallback is not used: the variable may be set at runtime): \
                 undefined CSS variable `--nope`; if it is set outside CSS (a style attribute), list it in \
                 \"extra_vars\" in tailwind-typed.json",
            ),
            (
                "--to-size",
                "`--to-size` is `var(--size)`: `--size` is defined on some elements only, so it has no one value",
            ),
            (
                "--to-inline",
                "`--to-inline` is `var(--inline-width)`: `--inline-width` is set outside CSS (\"extra_vars\"), so its \
                 value is not known at build time",
            ),
            (
                "--to-gutter",
                "`--to-gutter` is `var(--y)`: `--gutter` is `1rem`, but has another value somewhere (under a selector, \
                 in a media query or in a later rule), so it has no one value",
            ),
        ] {
            assert_eq!(var_px(&m, name), Err(why.to_string()));
        }
        // A manifest of a generator that doesn't say what has another value somewhere.
        m.vars_overridden = None;
        assert_eq!(
            var_px(&m, "--space-100"),
            Err("tw-manifest.json doesn't say which custom properties have another value somewhere (it is of an \
                 earlier cargo-tw): regenerate it with `cargo tw manifest`"
                .to_string())
        );
    }

    #[test]
    fn projects_agree() {
        let (a, mut b) = (manifest(), manifest());
        assert_eq!(var_px_in(&[("a", &a), ("b", &b)], "--space-100"), Ok(4.0));
        b.vars.insert("--space-100".into(), Some("6px".into()));
        b.vars.remove("--space-200");
        assert_eq!(
            var_px_in(&[("a", &a), ("b", &b)], "--space-100"),
            Err("`--space-100` is not the same in every project of this crate: 4px in the project of a; 6px in the \
                 project of b"
                .to_string())
        );
        assert!(var_px_in(&[("a", &a), ("b", &b)], "--space-200").unwrap_err().ends_with(
            "8px in the project of a; undefined CSS variable `--space-200`; did you mean `--space-100`? (in the \
             project of b)"
        ));
    }
}
