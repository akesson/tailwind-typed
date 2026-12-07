//! What `tw_px!` and `tw_rem!` ask the manifest: a custom property's length.

use crate::check::{undefined_var, var_defined, var_value};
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

/// A custom property's length in px: `--space-400: 1rem` is `16.0`. Follows
/// `var(--other)`; a rem is [`REM_PX`]. `Err` says why there is none.
pub fn var_px(m: &Manifest, name: &str) -> Result<f64, String> {
    // The name as the manifest has it (`--spacing-0.5`), or as CSS writes it (`--spacing-0\.5`).
    let name = &*if m.vars.contains_key(name) { name.to_string() } else { unescaped(name) };
    let Some(own) = m.vars.get(name) else {
        return Err(if !name.starts_with("--") {
            format!("`{name}` is not a custom property: its name starts with `--`")
        } else if var_defined(m, name, &[]) {
            format!("`{name}` is set outside CSS (\"extra_vars\"), so its value is not known at build time")
        } else {
            undefined_var(m, name)
        });
    };
    let Some(own) = own else {
        return Err(format!("`{name}` is defined on some elements only, so it has no one value"));
    };
    let Some(value) = var_value(m, name) else {
        return Err(format!("`{name}` is `{own}`, which leads to no one value"));
    };
    let via = if value == own { String::new() } else { format!(" (`{own}`)") };
    let value = value.trim();
    let number = |unit: &str| value.strip_suffix(unit).and_then(|n| n.parse::<f64>().ok()).filter(|n| n.is_finite());
    let px = if value == "0" { Some(0.0) } else { number("rem").map(|n| n * REM_PX).or_else(|| number("px")) };
    px.ok_or_else(|| format!("`{name}`{via} is `{value}`, not a length in px or rem"))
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

    #[test]
    fn a_length_in_px() {
        let mut m = manifest();
        // rem and px, and what `var()` leads to.
        assert_eq!(var_px(&m, "--space-100"), Ok(4.0));
        assert_eq!(var_px(&m, "--text-sm"), Ok(14.0));
        for (value, px) in [("12px", 12.0), ("0", 0.0), ("-0.5rem", -8.0), (".25rem", 4.0), ("var(--space-200)", 8.0)] {
            m.vars.insert("--x".into(), Some(value.into()));
            assert_eq!(var_px(&m, "--x"), Ok(px), "{value}");
        }
        // A name with a character that CSS escapes, as the manifest has it and as CSS writes it.
        m.vars.insert("--spacing-0.5".into(), Some("var(--space-100)".into()));
        assert_eq!(var_px(&m, "--spacing-0.5"), Ok(4.0));
        assert_eq!(var_px(&m, r"--spacing-0\.5"), Ok(4.0));
    }

    #[test]
    fn what_has_no_length() {
        let mut m = manifest();
        m.vars.insert("--loop".into(), Some("var(--loop)".into()));
        m.vars.insert("--percent".into(), Some("50%".into()));
        m.vars.insert("--inf".into(), Some("infpx".into()));
        for (name, why) in [
            ("--spcae-100", "undefined CSS variable `--spcae-100`; did you mean `--space-100`?"),
            (
                "--inline-width",
                "`--inline-width` is set outside CSS (\"extra_vars\"), so its value is not known at build time",
            ),
            ("--size", "`--size` is defined on some elements only, so it has no one value"),
            ("--text-brand", "`--text-brand` (`var(--success-200)`) is `#caedd5`, not a length in px or rem"),
            ("--text-sm--line-height", "`--text-sm--line-height` is `calc(1.25 / 0.875)`, not a length in px or rem"),
            ("--loop", "`--loop` is `var(--loop)`, which leads to no one value"),
            ("--percent", "`--percent` is `50%`, not a length in px or rem"),
            ("--inf", "`--inf` is `infpx`, not a length in px or rem"),
            ("space-100", "`space-100` is not a custom property: its name starts with `--`"),
        ] {
            assert_eq!(var_px(&m, name), Err(why.to_string()));
        }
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
