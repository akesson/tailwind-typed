//! Checks the classes in one `tw!` literal against the manifest.

use crate::datatype::{decode_arbitrary, segments, signature};
use crate::manifest::{Functional, Manifest, PropSet, VariantInfo};

/// A problem with part of the checked string. `start..end` are byte offsets
/// into the string the caller passed to [`check`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub start: usize,
    pub end: usize,
    pub message: String,
}

/// What a utility sets, if known.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Props {
    /// Valid; sets exactly these property keys.
    Known(Vec<String>),
    /// Valid (Tailwind accepts the shape), but which properties it sets
    /// couldn't be determined without asking Tailwind. Never conflicts.
    Unknown,
}

/// One class split into its parts.
#[derive(Debug)]
pub struct Candidate<'a> {
    /// Variants with their byte offsets within the class.
    pub variants: Vec<(usize, &'a str)>,
    /// Offset of `utility` within the class.
    pub utility_offset: usize,
    /// The utility without variants and without `!`.
    pub utility: &'a str,
    pub important: bool,
}

pub fn parse_candidate(class: &str) -> Candidate<'_> {
    let parts = segments(class, ':');
    let mut variants = Vec::new();
    let mut offset = 0;
    for part in &parts[..parts.len() - 1] {
        variants.push((offset, *part));
        offset += part.len() + 1;
    }
    let last = parts[parts.len() - 1];
    let (utility, important, shift) = if let Some(u) = last.strip_suffix('!') {
        (u, true, 0)
    } else if let Some(u) = last.strip_prefix('!') {
        (u, true, 1)
    } else {
        (last, false, 0)
    };
    Candidate { variants, utility_offset: offset + shift, utility, important }
}

/// One accepted class's identity for conflict detection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClassKey {
    pub class: String,
    /// Equal keys = same variant context, same `!`, same property set: the classes conflict.
    pub key: u64,
    pub props: Vec<String>,
}

/// What [`check_classes`] found.
#[derive(Debug, Default)]
pub struct Checked {
    pub diagnostics: Vec<Diagnostic>,
    /// The accepted classes whose properties are known, for conflict checks
    /// across `tw_fmt!` parts. Same rule as the conflicts within `input`.
    pub keys: Vec<ClassKey>,
}

/// Checks a whitespace-separated class list. Empty result = all good.
pub fn check(m: &Manifest, input: &str) -> Vec<Diagnostic> {
    check_classes(m, input).diagnostics
}

/// The second half of every conflict message: `both set `padding`; which one wins …`.
pub fn conflict_reason(props: &[String]) -> String {
    let props = props.iter().map(|p| format!("`{p}`")).collect::<Vec<_>>().join(", ");
    format!("both set {props}; which one wins depends on stylesheet order")
}

/// [`check_classes`] against the manifest of each project a crate belongs to
/// (`projects`: a name for messages, and the manifest; at least one). A class
/// list must pass in every project: a problem that not all of them have names
/// those that do. The conflict keys are the first project's.
pub fn check_classes_in(projects: &[(&str, &Manifest)], input: &str) -> Checked {
    let mut all = projects.iter().map(|(_, m)| check_classes(m, input));
    let mut first = all.next().expect("at least one project");
    let rest: Vec<Checked> = all.collect();
    if rest.iter().all(|c| c.diagnostics == first.diagnostics) {
        return first;
    }
    // (diagnostic, the projects that report it), in the order found
    let mut merged: Vec<(Diagnostic, Vec<&str>)> = Vec::new();
    for (checked, (name, _)) in std::iter::once(&first).chain(&rest).zip(projects) {
        for d in &checked.diagnostics {
            match merged.iter_mut().find(|(known, _)| known == d) {
                Some((_, names)) => names.push(name),
                None => merged.push((d.clone(), vec![name])),
            }
        }
    }
    merged.sort_by_key(|(d, _)| d.start);
    first.diagnostics = merged
        .into_iter()
        .map(|(mut d, names)| {
            if names.len() < projects.len() {
                d.message = format!("{} (in the project of {})", d.message, names.join(", "));
            }
            d
        })
        .collect();
    first
}

/// [`check`], plus the conflict keys of the accepted classes.
pub fn check_classes(m: &Manifest, input: &str) -> Checked {
    let mut diags = Vec::new();
    let mut keys: Vec<ClassKey> = Vec::new();
    let tokens = tokenize(input);

    // Variables a literal defines itself (`[--progress:40%]`) count as defined.
    let local_vars: Vec<&str> = tokens
        .iter()
        .filter_map(|(_, t)| {
            let u = parse_candidate(t).utility;
            let inner = u.strip_prefix('[')?.strip_suffix(']')?;
            let (prop, _) = inner.split_once(':')?;
            prop.starts_with("--").then_some(prop)
        })
        .collect();

    let mut seen_tokens: Vec<&str> = Vec::new();

    for &(start, token) in &tokens {
        let mut d =
            |s: usize, e: usize, message: String| diags.push(Diagnostic { start: start + s, end: start + e, message });
        let whole = token.len();

        if seen_tokens.contains(&token) {
            d(0, whole, format!("duplicate class `{token}`"));
            continue;
        }
        seen_tokens.push(token);

        if let Some(why) = m.collisions.get(token) {
            d(0, whole, format!("`{token}` collides with a legacy class: {why}"));
            continue;
        }

        let c = parse_candidate(token);
        let mut ok = true;

        for &(off, v) in &c.variants {
            if let Err(msg) = check_variant(m, v) {
                d(off, off + v.len(), msg);
                ok = false;
            } else if let Some((name, why)) = banned_variant(m, v) {
                d(off, off + v.len(), format!("variant `{name}:` is banned in this project: {why}"));
                ok = false;
            }
        }

        let (us, ue) = (c.utility_offset, c.utility_offset + c.utility.len());
        if let Some((pat, why)) = banned_utility(m, c.utility) {
            d(us, ue, format!("`{}` is banned in this project (`{pat}`): {why}", c.utility));
            continue;
        }

        let props = match resolve(m, c.utility) {
            Ok(p) => p,
            // Classes Tailwind generates nothing for, on purpose: they set nothing.
            Err(_) if c.variants.is_empty() && !c.important && marker(m, token).is_some() => {
                // `group`, `peer/item`: markers that `group-*:`/`peer-*:` variants select on.
                if marker(m, token).flatten().is_some_and(|n| n.is_empty() || n.contains('/')) {
                    d(0, whole, format!("`{token}`: the name after `/` must be a plain word, like `group/item`"));
                }
                continue;
            }
            Err(_) if c.variants.is_empty() && !c.important && m.legacy_classes.contains(token) => continue,
            Err(mut msg) => {
                if msg.starts_with("unknown utility") {
                    if let Some(s) = suggest(c.utility, m.classes.keys().map(String::as_str)) {
                        msg.push_str(&format!("; did you mean `{s}`?"));
                    }
                }
                d(us, ue, msg);
                continue;
            }
        };

        for (name, (vs, ve)) in var_refs(c.utility) {
            if !var_defined(m, name, &local_vars) {
                // A near name is most likely a typo; otherwise the variable
                // may be one that CSS never sets.
                let hint = match suggest(name, m.vars.keys().map(String::as_str)) {
                    Some(s) => format!("; did you mean `{s}`?"),
                    None => "; if it is set outside CSS (a style attribute), list it in \"extra_vars\" \
                             in tailwind-typed.json"
                        .to_string(),
                };
                d(us + vs, us + ve, format!("undefined CSS variable `{name}`{hint}"));
                ok = false;
            }
        }
        if let Some(msg) = var_type_mismatch(m, c.utility) {
            d(us, ue, msg);
            ok = false;
        }
        if let Some(msg) = hex_is_token(m, c.utility) {
            d(us, ue, msg);
            ok = false;
        }

        if let (true, Props::Known(props)) = (ok, props) {
            let mut ctx: Vec<&str> = c.variants.iter().map(|(_, v)| *v).collect();
            ctx.sort_unstable();
            let key = fnv1a(format!("{}|{}|{}", ctx.join(":"), c.important, props.join(",")).as_bytes());
            if let Some(other) = keys.iter().find(|k| k.key == key) {
                d(0, whole, format!("`{token}` conflicts with `{}`: {}", other.class, conflict_reason(&props)));
            }
            keys.push(ClassKey { class: token.to_string(), key, props });
        }
    }
    Checked { diagnostics: diags, keys }
}

/// FNV-1a, 64 bit: stable across compiler runs and platforms (unlike `DefaultHasher`).
pub fn fnv1a(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3))
}

/// Whitespace-separated classes with their byte offsets.
pub fn tokenize(input: &str) -> Vec<(usize, &str)> {
    let mut out = Vec::new();
    let mut start = None;
    for (i, ch) in input.char_indices() {
        match (ch.is_whitespace(), start) {
            (true, Some(s)) => {
                out.push((s, &input[s..i]));
                start = None;
            }
            (false, None) => start = Some(i),
            _ => {}
        }
    }
    if let Some(s) = start {
        out.push((s, &input[s..]));
    }
    out
}

// ---------------------------------------------------------------------------
// Utilities

/// Resolves a utility (no variants, no `!`) to what it sets, or explains why
/// Tailwind would drop it. Unknown utilities get a message starting with
/// `unknown utility` (without a "did you mean" suggestion).
pub fn resolve(m: &Manifest, utility: &str) -> Result<Props, String> {
    if utility.is_empty() {
        return Err("empty utility".into());
    }
    if let Some((set, _)) = m.class(utility) {
        return Ok(known(m, set));
    }
    if let Some(inner) = utility.strip_prefix('[').and_then(|u| u.strip_suffix(']')) {
        return arbitrary_property(inner);
    }

    let (base, modifier) = split_modifier(utility);
    let negative = base.starts_with('-');
    let name = base.strip_prefix('-').unwrap_or(base);
    let sign = if negative { "-" } else { "" };

    // `bg-red-500/50`, `text-sm/6`: a known class plus a modifier.
    let mut first_err = None;
    if let Some(modifier) = modifier {
        if let Some((set, takes_modifier)) = m.class(base) {
            // `w-7/9` also lands here (`w-7` exists); if the modifier is
            // rejected, the fraction reading below may still accept it.
            match longest_root(m, name).filter(|_| takes_modifier) {
                Some(root) => match with_modifier(m, root, known(m, set), modifier, base) {
                    Ok(p) => return Ok(p),
                    Err(e) => first_err = e,
                },
                None => first_err = Some(format!("`{base}` does not take a modifier (`/{modifier}`)")),
            }
        }
    }

    // `rounded`, `shadow`: a functional root on its own
    if let Some(alone) = m.functional.get(name).filter(|_| !negative).and_then(|f| f.alone) {
        return match modifier {
            Some(md) => with_modifier(m, name, known(m, alone), md, base).map_err(Option::unwrap_or_default),
            None => Ok(known(m, alone)),
        };
    }

    // Try roots longest first: `border-t-2` is `border-t` + `2`, not `border` + `t-2`.
    let mut root_err = None;
    for (root, value) in root_splits(m, name) {
        let f = &m.functional[root];
        let shapes = if negative { &f.neg } else { &f.bare };
        let fraction = modifier.filter(|md| is_digits(value) && is_digits(md));
        let result = match (fraction, shapes.get("fraction")) {
            // `w-7/9`, `-top-1/2`: a fraction if the root takes one, otherwise a modifier
            (Some(_), Some(&set)) => Ok(known(m, set)),
            _ => resolve_value(m, root, f, value, negative).and_then(|p| match modifier {
                Some(_) if !value_takes_modifier(m, f, value) => {
                    Err(Some(format!("`{sign}{root}-{value}` does not take a modifier")))
                }
                Some(md) => with_modifier(m, root, p, md, &format!("{sign}{root}-{value}")),
                None => Ok(p),
            }),
        };
        match result {
            Ok(p) => return Ok(p),
            Err(Some(e)) if root_err.is_none() => root_err = Some(e),
            Err(_) => {}
        }
    }
    if let Some(e) = root_err.or(first_err) {
        return Err(e);
    }
    Err(format!("unknown utility `{utility}`: Tailwind {} generates nothing for it", m.tailwind))
}

fn known(m: &Manifest, set: PropSet) -> Props {
    Props::Known(m.props(set).to_vec())
}

fn arbitrary_property(inner: &str) -> Result<Props, String> {
    let (prop, value) = inner
        .split_once(':')
        .ok_or_else(|| format!("arbitrary property `[{inner}]` needs the form `[property:value]`"))?;
    let valid_name = !prop.is_empty()
        && prop.trim_start_matches('-').chars().next().is_some_and(|c| c.is_ascii_alphabetic())
        && prop.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if !valid_name || value.is_empty() {
        return Err(format!("invalid arbitrary property `[{inner}]`"));
    }
    Ok(Props::Known(vec![prop.to_string()]))
}

/// `(root, value)` pairs for every functional root `name` starts with, longest root first.
fn root_splits<'a>(m: &'a Manifest, name: &'a str) -> Vec<(&'a str, &'a str)> {
    let bytes = name.as_bytes();
    let mut out = Vec::new();
    let mut depth = 0i32;
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            b'[' | b'(' => depth += 1,
            b']' | b')' => depth -= 1,
            b'-' if depth == 0 && i > 0 && i + 1 < bytes.len() => {
                if let Some((root, _)) = m.functional.get_key_value(&name[..i]) {
                    out.push((root.as_str(), &name[i + 1..]));
                }
            }
            _ => {}
        }
    }
    out.reverse();
    out
}

/// The root a class belongs to: the class itself (`shadow`) or its longest root prefix.
fn longest_root<'a>(m: &'a Manifest, name: &'a str) -> Option<&'a str> {
    m.functional.get_key_value(name).map(|(k, _)| k.as_str()).or_else(|| root_splits(m, name).first().map(|(r, _)| *r))
}

/// `Err(None)`: this root doesn't apply, try a shorter one.
/// `Err(Some(msg))`: the root applies but rejects the value.
fn resolve_value(
    m: &Manifest,
    root: &str,
    f: &Functional,
    value: &str,
    negative: bool,
) -> Result<Props, Option<String>> {
    let neg = if negative { "-" } else { "" };
    if let Some(inner) = value.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
        let decoded = decode_arbitrary(inner);
        if negative {
            if f.neg_arb.is_empty() {
                return Err(None);
            }
            return match sample_result(m, &f.neg_arb, &decoded) {
                Some(Some(set)) => Ok(known(m, set)),
                Some(None) => {
                    Err(Some(format!("`-{root}-[{inner}]`: Tailwind {} generates nothing for this value", m.tailwind)))
                }
                None => Ok(Props::Unknown),
            };
        }
        if let Some(hint) = type_hint(&decoded) {
            if let Some(&s) = f.arb_typed.get(hint) {
                return Ok(known(m, s));
            }
            if m.data_types.iter().any(|t| t == hint) {
                return Err(Some(format!("`{root}-` does not accept a `{hint}` value")));
            }
        }
        if f.arb.is_empty() {
            return Err(None);
        }
        return match sample_result(m, &f.arb, &decoded) {
            Some(Some(set)) => Ok(known(m, set)),
            Some(None) => Err(Some(format!(
                "`{neg}{root}-[{inner}]`: Tailwind {} generates nothing for this `{root}-` value",
                m.tailwind
            ))),
            None => Ok(Props::Unknown),
        };
    }
    if let Some(inner) = value.strip_prefix('(').and_then(|v| v.strip_suffix(')')) {
        if negative {
            return f.neg.get("var").map(|&s| known(m, s)).ok_or(None);
        }
        if !inner.starts_with("--") {
            if let Some((hint, var)) = inner.split_once(':') {
                if var.starts_with("--") {
                    return match f.var_typed.get(hint) {
                        Some(&s) => Ok(known(m, s)),
                        None if f.var.is_some() => Err(Some(format!("`{root}-` does not accept a `{hint}` variable"))),
                        None => Err(None),
                    };
                }
            }
            return Err(Some(format!("`({inner})` must be a CSS variable, like `{root}-(--my-var)`")));
        }
        return f.var.map(|s| known(m, s)).ok_or(None);
    }
    let shapes = if negative { &f.neg } else { &f.bare };
    let shape = bare_shape(value).ok_or(None)?;
    shapes.get(shape).map(|&s| known(m, s)).ok_or_else(|| {
        if shapes.is_empty() {
            None
        } else {
            Some(format!("`{neg}{root}-` does not accept the bare value `{value}`"))
        }
    })
}

/// The probe sample with the same type signature as `decoded_value`.
fn sample_index(m: &Manifest, decoded_value: &str) -> Option<usize> {
    let sig = signature(&m.data_types, decoded_value);
    m.sample_signatures().iter().position(|&s| s == sig)
}

/// The probe result for that sample: `Some(Some(set))` accepted,
/// `Some(None)` rejected, `None` no matching sample.
fn sample_result(m: &Manifest, results: &[Option<PropSet>], decoded_value: &str) -> Option<Option<PropSet>> {
    sample_index(m, decoded_value).map(|i| results.get(i).copied().flatten())
}

/// `length` in `[length:var(--x)]`.
fn type_hint(decoded: &str) -> Option<&str> {
    let (hint, _) = decoded.split_once(':')?;
    (!hint.is_empty() && hint.chars().all(|c| c.is_ascii_lowercase() || c == '-')).then_some(hint)
}

fn bare_shape(value: &str) -> Option<&'static str> {
    if value == "0" {
        return Some("zero");
    }
    if is_digits(value) {
        return (!value.starts_with('0')).then_some("int");
    }
    let (int, frac) = value.split_once('.')?;
    if !is_digits(frac) || !(int.is_empty() || is_digits(int)) || frac.ends_with('0') {
        return None;
    }
    // Tailwind: Number(v) % 0.25 === 0 && String(Number(v)) === v
    let n: f64 = value.parse().ok()?;
    if format!("{n}") != value {
        return None;
    }
    Some(if (n * 4.0).fract() == 0.0 { "quarter" } else { "decimal" })
}

fn is_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

fn split_modifier(utility: &str) -> (&str, Option<&str>) {
    let parts = segments(utility, '/');
    if parts.len() < 2 {
        return (utility, None);
    }
    let modifier = parts[parts.len() - 1];
    (&utility[..utility.len() - modifier.len() - 1], Some(modifier))
}

/// Modifiers depend on the value: `border-[red]/50` is a color with opacity,
/// `border-2/50` is nothing.
fn value_takes_modifier(m: &Manifest, f: &Functional, value: &str) -> bool {
    if let Some(inner) = value.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
        return match sample_index(m, &decode_arbitrary(inner)) {
            Some(i) => f.arb_mod.get(i).copied().unwrap_or(false),
            None => true, // unverifiable: don't reject
        };
    }
    if value.starts_with('(') {
        return f.mod_ok.iter().any(|s| s == "var");
    }
    bare_shape(value).is_some_and(|shape| f.mod_ok.iter().any(|s| s == shape))
}

/// The utility's properties with `/modifier` applied, if the root accepts it.
fn with_modifier(m: &Manifest, root: &str, props: Props, modifier: &str, base: &str) -> Result<Props, Option<String>> {
    let Some(md) = m.functional.get(root).and_then(|f| f.modifier.as_ref()) else {
        return Err(Some(format!("`{base}` does not take a modifier (`/{modifier}`)")));
    };
    let ok = if modifier.starts_with('[') && modifier.ends_with(']') {
        md.arb
    } else if modifier.starts_with("(--") && modifier.ends_with(')') {
        md.var
    } else if is_digits(modifier) {
        md.int
    } else if bare_shape(modifier).is_some() {
        md.decimal
    } else {
        md.named.iter().any(|n| n == modifier)
    };
    if !ok {
        return Err(Some(format!("`{base}` does not accept the modifier `/{modifier}`")));
    }
    Ok(match props {
        Props::Known(mut p) => {
            p.extend(md.adds.iter().cloned());
            p.sort();
            p.dedup();
            Props::Known(p)
        }
        Props::Unknown => Props::Unknown,
    })
}

// ---------------------------------------------------------------------------
// Variants

fn check_variant(m: &Manifest, v: &str) -> Result<(), String> {
    if v.starts_with('[') {
        return if v.ends_with(']') && v.len() > 2 {
            Ok(())
        } else {
            Err(format!("malformed arbitrary variant `{v}:`"))
        };
    }
    if variant_ok(m, v) {
        return Ok(());
    }
    let names = m.variants.iter().filter(|x| x.kind == "static").map(|x| x.name.as_str());
    let hint = suggest(v, names).map(|s| format!("; did you mean `{s}:`?")).unwrap_or_default();
    Err(format!("unknown variant `{v}:`{hint}"))
}

fn variant_ok(m: &Manifest, v: &str) -> bool {
    if let Some(info) = m.variants.iter().find(|x| x.name == v) {
        // A functional or compound variant needs a value (`data-open`, `group-hover`)
        return info.kind == "static";
    }
    // Functional/compound: `name-rest` (`@` takes no dash: `@md`).
    for info in m.variants.iter().filter(|x| x.kind != "static") {
        let Some(rest) = v.strip_prefix(info.name.as_str()).and_then(|r| r.strip_prefix(variant_sep(&info.name)))
        else {
            continue;
        };
        if rest.is_empty() {
            continue;
        }
        let (rest, label) = match segments(rest, '/').as_slice() {
            [r, l] => (*r, Some(*l)),
            _ => (rest, None),
        };
        if label.is_some_and(|l| l.is_empty()) || (label.is_some() && !info.named) {
            continue;
        }
        let ok = if info.kind == "compound" {
            child_variant_ok(m, info, rest)
        } else if let Some(inner) = rest.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            info.arbitrary && (!info.attr || attr_selector_ok(&decode_arbitrary(inner)))
        } else {
            let bare_word = info.bare_word
                && !rest.contains(['[', ']', '(', ')'])
                && !rest.contains(|ch| info.bare_reject.contains(ch));
            info.values.iter().any(|x| x == rest)
                || ((bare_word || (info.bare_number && is_digits(rest))) && (!info.attr || attr_selector_ok(rest)))
        };
        if ok {
            return true;
        }
    }
    false
}

/// What follows a functional variant's name: `data-open`, but `@md` (Tailwind's rule).
fn variant_sep(name: &str) -> &'static str {
    if name == "@" {
        ""
    } else {
        "-"
    }
}

fn child_variant_ok(m: &Manifest, parent: &VariantInfo, child: &str) -> bool {
    if child.starts_with('[') {
        return parent.arbitrary && child.ends_with(']');
    }
    // The child's own name, as registered (`hover`, `data`, `group`, `@min`)
    let child_name = m
        .variants
        .iter()
        .filter(|x| child == x.name || child.starts_with(&format!("{}{}", x.name, variant_sep(&x.name))))
        .map(|x| x.name.as_str())
        .max_by_key(|n| n.len());
    match child_name {
        Some(n) => parent.children.iter().any(|c| c == n) && variant_ok(m, child),
        None => false,
    }
}

/// A `group`/`peer` marker class and its name: `Some(None)` for `group`,
/// `Some(Some("item"))` for `group/item`. These are the compound variants that
/// take a name (`group-hover/item:`).
fn marker<'a>(m: &Manifest, token: &'a str) -> Option<Option<&'a str>> {
    let (root, name) = match token.split_once('/') {
        Some((r, n)) => (r, Some(n)),
        None => (token, None),
    };
    m.variants.iter().any(|v| v.kind == "compound" && v.named && v.name == root).then_some(name)
}

/// `[data-VALUE]` is a valid attribute selector (Tailwind 4.3 checks this for
/// `data-*` and `aria-*`): a name, optionally an operator and a value, and a
/// case flag after a quoted or unquoted value.
fn attr_selector_ok(value: &str) -> bool {
    let name_end = value.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_' || c == '-')).unwrap_or(value.len());
    let rest = value[name_end..].trim_start();
    if rest.is_empty() {
        return name_end == value.len();
    }
    let Some(rest) = ["~=", "|=", "^=", "$=", "*=", "="].iter().find_map(|op| rest.strip_prefix(op)) else {
        return false;
    };
    let rest = rest.trim_start();
    let after = match rest.chars().next() {
        Some(q @ ('"' | '\'')) => {
            let mut chars = rest[1..].char_indices();
            let mut end = None;
            while let Some((i, ch)) = chars.next() {
                match ch {
                    '\\' => {
                        chars.next();
                    }
                    _ if ch == q => {
                        end = Some(i + 2);
                        break;
                    }
                    _ => {}
                }
            }
            match end {
                Some(e) => &rest[e..],
                None => return false,
            }
        }
        _ => {
            let e = rest.find(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | '[' | ']')).unwrap_or(rest.len());
            &rest[e..]
        }
    };
    let flag = after.trim();
    flag.is_empty() || (after.starts_with(char::is_whitespace) && matches!(flag, "i" | "I" | "s" | "S"))
}

fn banned_variant<'a>(m: &'a Manifest, v: &str) -> Option<(&'a str, &'a str)> {
    // `hover` also bans `group-hover`, `peer-hover/x`, `not-hover`.
    m.bans.variants.iter().find_map(|(name, why)| {
        let hit = v == name
            || v.ends_with(&format!("-{name}"))
            || v.contains(&format!("-{name}/"))
            || v.starts_with(&format!("{name}/"));
        hit.then_some((name.as_str(), why.as_str()))
    })
}

fn banned_utility<'a>(m: &'a Manifest, utility: &str) -> Option<(&'a str, &'a str)> {
    m.bans.utilities.iter().find_map(|(pat, why)| pattern_matches(pat, utility).then_some((pat.as_str(), why.as_str())))
}

/// A config pattern: exact, or a prefix when it ends in `*`.
fn pattern_matches(pat: &str, s: &str) -> bool {
    match pat.strip_suffix('*') {
        Some(prefix) => s.starts_with(prefix),
        None => s == pat,
    }
}

// ---------------------------------------------------------------------------
// CSS variables

/// `--name` references in a utility with their byte ranges: `p-(--x)`,
/// `bg-(color:--x)`, `w-[calc(var(--x)*2)]`, `[margin:var(--x)]`.
fn var_refs(utility: &str) -> Vec<(&str, (usize, usize))> {
    let mut out = Vec::new();
    let bytes = utility.as_bytes();
    let mut i = 0;
    while i + 1 < bytes.len() {
        let after_open = i > 0 && matches!(bytes[i - 1], b'(' | b':');
        let in_var = utility[..i].ends_with("var(");
        if bytes[i] == b'-' && bytes[i + 1] == b'-' && (after_open || in_var) {
            let start = i;
            let mut j = i + 2;
            while j < bytes.len() && (bytes[j].is_ascii_alphanumeric() || bytes[j] == b'-' || bytes[j] == b'_') {
                j += 1;
            }
            // `[--x:1]` defines rather than references
            let is_definition = start == 1 && bytes[0] == b'[';
            if j > start + 2 && !is_definition {
                out.push((&utility[start..j], (start, j)));
            }
            i = j;
        } else {
            i += 1;
        }
    }
    out
}

fn var_defined(m: &Manifest, name: &str, local: &[&str]) -> bool {
    m.vars.contains_key(name)
        || name.starts_with("--tw-")
        || local.contains(&name)
        || m.extra_vars.iter().any(|p| pattern_matches(p, name))
}

/// The variable's value with `var(--other)` chains followed, if it's known
/// and doesn't depend on another unknown variable.
fn var_value<'a>(m: &'a Manifest, name: &str) -> Option<&'a str> {
    let mut value = m.vars.get(name)?.as_deref()?;
    for _ in 0..10 {
        let Some(inner) = value.strip_prefix("var(").and_then(|v| v.strip_suffix(')')) else { break };
        let next = inner.split(',').next()?.trim();
        value = m.vars.get(next)?.as_deref()?;
    }
    (!value.contains("var(")).then_some(value)
}

/// `bg-(--space-200)`: Tailwind can't see the variable's value, so it
/// assumes a type (bg-(--x) is `background-color`). If the actual value
/// would select different properties, the declaration is invalid at runtime.
fn var_type_mismatch(m: &Manifest, utility: &str) -> Option<String> {
    let (base, _) = split_modifier(utility);
    if base.starts_with('-') {
        return None;
    }
    for (root, value) in root_splits(m, base) {
        let Some(var) = value.strip_prefix("(--").and_then(|v| v.strip_suffix(')')) else { continue };
        let var = format!("--{var}");
        let f = &m.functional[root];
        let as_var = f.var?;
        let actual = var_value(m, &var)?;
        let as_value = sample_result(m, &f.arb, actual)??;
        if as_value == as_var {
            return None;
        }
        let show = |s: PropSet| m.props(s).iter().map(|p| format!("`{p}`")).collect::<Vec<_>>().join(", ");
        let fix = f
            .var_typed
            .iter()
            .filter(|(t, &s)| s == as_value && crate::datatype::is_type(t, actual))
            .map(|(t, _)| t.as_str())
            .min_by_key(|t| m.data_types.iter().position(|d| d == t))
            .map(|t| format!("; if that's what you mean, write `{root}-({t}:{var})`"))
            .unwrap_or_default();
        return Some(format!(
            "`{utility}` sets {} but `{var}` is `{actual}`, which `{root}-` would use for {}{fix}",
            show(as_var),
            show(as_value)
        ));
    }
    None
}

/// `bg-[#caedd5]` when `--success-200: #caedd5` exists.
fn hex_is_token(m: &Manifest, utility: &str) -> Option<String> {
    let (base, modifier) = split_modifier(utility);
    let open = base.find("-[#")?;
    let root = &base[..open];
    let hex = base[open + 2..].strip_suffix(']')?;
    let want = normalize_hex(hex)?;
    let mut matches: Vec<&str> = m
        .vars
        .iter()
        .filter(|(_, v)| v.as_deref().and_then(normalize_hex).as_deref() == Some(want.as_str()))
        .map(|(k, _)| k.as_str())
        .collect();
    if matches.is_empty() {
        return None;
    }
    matches.sort_unstable();
    matches.truncate(3);
    let modifier = modifier.map(|md| format!("/{md}")).unwrap_or_default();
    let fixes: Vec<String> = matches
        .iter()
        .map(|var| {
            // A theme color has its own utility: `bg-red-500` rather than `bg-(--color-red-500)`
            match var.strip_prefix("--color-").map(|c| format!("{root}-{c}")) {
                Some(class) if m.class(&class).is_some() => format!("`{class}{modifier}`"),
                _ => format!("`{root}-({var}){modifier}`"),
            }
        })
        .collect();
    Some(format!(
        "`{hex}` is the value of {}; write {} so it follows the token",
        matches.iter().map(|v| format!("`{v}`")).collect::<Vec<_>>().join(", "),
        fixes.join(" or ")
    ))
}

fn normalize_hex(v: &str) -> Option<String> {
    let h = v.trim().strip_prefix('#')?.to_ascii_lowercase();
    if !h.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    match h.len() {
        3 | 4 => Some(h.chars().flat_map(|c| [c, c]).collect()),
        6 | 8 => Some(h),
        _ => None,
    }
    .map(|h| h.strip_suffix("ff").filter(|s| s.len() == 6).map(str::to_string).unwrap_or(h))
}

// ---------------------------------------------------------------------------

/// The closest name within a typo's distance, if any.
pub fn suggest<'a>(word: &str, names: impl Iterator<Item = &'a str>) -> Option<&'a str> {
    let max = (word.len() / 4).clamp(1, 3);
    names
        .filter(|n| n.len().abs_diff(word.len()) <= max)
        .map(|n| (levenshtein(word, n), n))
        .filter(|(d, _)| *d <= max)
        .min_by(|a, b| a.0.cmp(&b.0).then(a.1.len().cmp(&b.1.len())).then(a.1.cmp(b.1)))
        .map(|(_, n)| n)
}

fn levenshtein(a: &str, b: &str) -> usize {
    let b: Vec<char> = b.chars().collect();
    let mut prev: Vec<usize> = (0..=b.len()).collect();
    for (i, ca) in a.chars().enumerate() {
        let mut cur = vec![i + 1];
        for (j, cb) in b.iter().enumerate() {
            cur.push((prev[j] + (ca != *cb) as usize).min(prev[j + 1] + 1).min(cur[j] + 1));
        }
        prev = cur;
    }
    prev[b.len()]
}

#[cfg(test)]
mod tests {
    use super::attr_selector_ok;

    /// Tailwind 4.3's answers for `data-[…]` (see tests/fixture/variants.txt).
    #[test]
    fn attribute_selectors() {
        for ok in ["x", "a=b", "a=\"b c\"", "a=b i", "a~=b", "a^=\"x\"", "open=", "=x", "a=\"b\" s", "a = b", "a=\"]\""]
        {
            assert!(attr_selector_ok(ok), "{ok}");
        }
        for bad in ["a b", ".x", "@x", "a.b", "a=\"b\" x", "a=b\"", "&:hover"] {
            assert!(!attr_selector_ok(bad), "{bad}");
        }
    }
}
