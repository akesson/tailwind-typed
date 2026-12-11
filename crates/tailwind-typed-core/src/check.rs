//! Checks the classes in one `tw!` literal against the manifest.

use crate::datatype::{decode_arbitrary, segments, signature};
use crate::manifest::{Functional, Manifest, Modifier, PropSet, VariantInfo, NESTED_VARIANTS_VERSION};

/// A problem with part of the checked string. `start..end` are byte offsets
/// into the string the caller passed to [`check`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub start: usize,
    pub end: usize,
    pub message: String,
    /// The text to write instead of `start..end`, when there is exactly one
    /// (`h-[1rem]` → `h-4`): what `cargo tw verify --fix` writes.
    pub fix: Option<String>,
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
                // Written only when every project names the same class.
                let utility = &input[d.start..d.end];
                if !projects
                    .iter()
                    .all(|(_, m)| crate::named::arbitrary_is_named(m, utility).and_then(|(_, f)| f) == d.fix)
                {
                    d.fix = None;
                }
            }
            d
        })
        .collect();
    first
}

/// A plain class list where `tw_fmt!` takes one (an argument, a branch of
/// one): [`check_classes_in`], or why the string is no class list (a
/// placeholder, an unmatched brace).
pub fn check_class_list(projects: &[(&str, &Manifest)], value: &str) -> Checked {
    let error = |d| Checked { diagnostics: vec![d], keys: Vec::new() };
    match crate::format::parse_format(value) {
        Err(d) => error(d),
        Ok(f) => match f.placeholders.first() {
            Some(ph) => error(Diagnostic {
                start: ph.start,
                end: ph.end,
                message: "a class list in a tw_fmt! argument takes no placeholders; use tw! with consts".into(),
                fix: None,
            }),
            None => check_classes_in(projects, value),
        },
    }
}

/// Set (to anything but `0`): the manifest's legacy collisions are not errors.
/// The way out when the legacy stylesheet is written by a build that needs a
/// crate compiled which collides with a rule that the stylesheet on disk
/// still has: build with it, then regenerate the manifest.
pub const SKIP_COLLISIONS_ENV: &str = "TAILWIND_TYPED_SKIP_COLLISIONS";

/// Whether [`SKIP_COLLISIONS_ENV`] is set.
pub fn skip_collisions() -> bool {
    std::env::var_os(SKIP_COLLISIONS_ENV).is_some_and(|v| !v.is_empty() && v != "0")
}

/// [`check`], plus the conflict keys of the accepted classes.
pub fn check_classes(m: &Manifest, input: &str) -> Checked {
    let mut diags = Vec::new();
    let mut keys: Vec<ClassKey> = Vec::new();
    let tokens = tokenize(input);
    let local_vars = local_vars(&tokens);
    let mut seen_tokens: Vec<&str> = Vec::new();

    for &(start, token) in &tokens {
        let mut d = |s: usize, e: usize, message: String, fix: Option<String>| {
            diags.push(Diagnostic { start: start + s, end: start + e, message, fix })
        };
        let whole = token.len();

        if seen_tokens.contains(&token) {
            d(0, whole, format!("duplicate class `{token}`"), None);
            continue;
        }
        seen_tokens.push(token);

        if let Some(why) = m.collisions.get(token) {
            d(0, whole, format!("`{token}` collides with a legacy class: {why}"), None);
            continue;
        }

        let c = parse_candidate(token);
        let Some(props) = class_props(m, token, &c, &local_vars, &mut d) else { continue };
        let mut ctx: Vec<&str> = c.variants.iter().map(|(_, v)| *v).collect();
        ctx.sort_unstable();
        let key = fnv1a(format!("{}|{}|{}", ctx.join(":"), c.important, props.join(",")).as_bytes());
        if let Some(other) = keys.iter().find(|k| k.key == key) {
            d(0, whole, format!("`{token}` conflicts with `{}`: {}", other.class, conflict_reason(&props)), None);
        }
        keys.push(ClassKey { class: token.to_string(), key, props });
    }
    Checked { diagnostics: diags, keys }
}

/// The variables a literal defines itself (`[--progress:40%]`): they count as defined.
fn local_vars<'a>(tokens: &[(usize, &'a str)]) -> Vec<&'a str> {
    tokens
        .iter()
        .filter_map(|(_, t)| {
            let (u, _) = split_modifier(parse_candidate(t).utility);
            let inner = u.strip_prefix('[')?.strip_suffix(']')?;
            let (prop, _) = inner.split_once(':')?;
            prop.starts_with("--").then_some(prop)
        })
        .collect()
}

/// What the class `token` (parsed: `c`) sets, if nothing is wrong with it and
/// that is known: what a conflict is found by. What is wrong goes to `d`, as
/// a byte range of the token and a message.
fn class_props(
    m: &Manifest,
    token: &str,
    c: &Candidate,
    local_vars: &[&str],
    d: &mut impl FnMut(usize, usize, String, Option<String>),
) -> Option<Vec<String>> {
    let variants_ok = check_variants(m, c, d);
    let (us, ue) = (c.utility_offset, c.utility_offset + c.utility.len());
    if let Some((pat, why)) = banned_utility(m, c.utility) {
        d(us, ue, format!("`{}` is banned in this project (`{pat}`): {why}", c.utility), None);
        return None;
    }
    let props = utility_props(m, token, c, d)?;
    let values_ok = check_values(m, c, local_vars, d);
    match props {
        Props::Known(props) if variants_ok && values_ok => Some(props),
        _ => None,
    }
}

/// Whether every variant of the class is one Tailwind has and the project allows.
fn check_variants(m: &Manifest, c: &Candidate, d: &mut impl FnMut(usize, usize, String, Option<String>)) -> bool {
    let mut ok = true;
    for &(off, v) in &c.variants {
        if let Err(msg) = check_variant(m, v) {
            d(off, off + v.len(), msg, None);
            ok = false;
        } else if let Some((name, why)) = banned_variant(m, v) {
            d(off, off + v.len(), format!("variant `{name}:` is banned in this project: {why}"), None);
            ok = false;
        }
    }
    ok
}

/// [`resolve`] of the class's utility. `None` for one Tailwind generates
/// nothing for: a mistake (said to `d`), or a class that sets nothing on
/// purpose (a marker, a legacy class).
fn utility_props(
    m: &Manifest,
    token: &str,
    c: &Candidate,
    d: &mut impl FnMut(usize, usize, String, Option<String>),
) -> Option<Props> {
    let mut msg = match resolve(m, c.utility) {
        Ok(props) => return Some(props),
        Err(msg) => msg,
    };
    if c.variants.is_empty() && !c.important {
        // `group`, `peer/item`: markers that `group-*:`/`peer-*:` variants select on.
        if let Some(name) = marker(m, token) {
            if name.is_some_and(|n| n.is_empty() || n.contains('/')) {
                d(
                    0,
                    token.len(),
                    format!("`{token}`: the name after `/` must be a plain word, like `group/item`"),
                    None,
                );
            }
            return None;
        }
        if m.legacy_classes.contains(token) {
            return None;
        }
    }
    if msg.starts_with("unknown utility") {
        if let Some(s) = suggest(c.utility, m.classes.keys().map(String::as_str)) {
            msg.push_str(&format!("; did you mean `{s}`?"));
        }
    }
    d(c.utility_offset, c.utility_offset + c.utility.len(), msg, None);
    None
}

/// Whether the values in the utility are ones to use: variables that are
/// defined and of the type the utility takes, no color written out that the
/// theme has a name for.
fn check_values(
    m: &Manifest,
    c: &Candidate,
    local_vars: &[&str],
    d: &mut impl FnMut(usize, usize, String, Option<String>),
) -> bool {
    let (us, ue) = (c.utility_offset, c.utility_offset + c.utility.len());
    let mut ok = true;
    for (name, (vs, ve)) in var_refs(c.utility) {
        if !var_defined(m, name, local_vars) {
            d(us + vs, us + ve, undefined_var(m, name), None);
            ok = false;
        }
    }
    for msg in [var_type_mismatch(m, c.utility), hex_is_token(m, c.utility)].into_iter().flatten() {
        d(us, ue, msg, None);
        ok = false;
    }
    if let Some((msg, fix)) = crate::named::arbitrary_is_named(m, c.utility) {
        d(us, ue, msg, fix);
        ok = false;
    }
    ok
}

/// The message for a variable that nothing defines. A near name is most
/// likely a typo; otherwise the variable may be one that CSS never sets.
pub(crate) fn undefined_var(m: &Manifest, name: &str) -> String {
    let hint = match suggest(name, m.vars.keys().map(String::as_str)) {
        Some(s) => format!("; did you mean `{s}`?"),
        None => "; if it is set outside CSS (a style attribute), list it in \"extra_vars\" \
                 in tailwind-typed.json"
            .to_string(),
    };
    format!("undefined CSS variable `{name}`{hint}")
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

    let (base, modifier) = split_modifier(utility);
    // `[color:red]`, `[color:red]/50`
    if let Some(inner) = base.strip_prefix('[').and_then(|b| b.strip_suffix(']')) {
        let props = arbitrary_property(inner)?;
        return match (modifier, &m.property_modifier) {
            (None, _) => Ok(props),
            (Some(modifier), Some(md)) if modifier_ok(md, modifier) => Ok(props),
            (Some(modifier), _) => Err(format!("`{base}` does not accept the modifier `/{modifier}`")),
        };
    }
    let negative = base.starts_with('-');
    let name = base.strip_prefix('-').unwrap_or(base);

    // `bg-red-500/50`, `text-sm/6`: a known class plus a modifier. `w-7/9`
    // also lands here (`w-7` exists); if the modifier is rejected, the
    // fraction reading below may still accept it.
    let class_err = match modifier.and_then(|md| class_with_modifier(m, base, name, md)) {
        Some(Ok(props)) => return Ok(props),
        Some(Err(e)) => e,
        None => None,
    };
    if let Some(result) = root_alone(m, base, modifier) {
        return result;
    }

    // Try roots longest first: `border-t-2` is `border-t` + `2`, not `border` + `t-2`.
    let mut root_err = None;
    for (root, value) in root_splits(m, name) {
        match root_value(m, root, value, negative, modifier) {
            Ok(p) => return Ok(p),
            Err(Some(e)) if root_err.is_none() => root_err = Some(e),
            Err(_) => {}
        }
    }
    Err(root_err
        .or(class_err)
        .unwrap_or_else(|| format!("unknown utility `{utility}`: Tailwind {} generates nothing for it", m.tailwind)))
}

/// `base/modifier` where `base` is a class of the manifest (`name`: it without
/// its `-`); `None` where it is not.
fn class_with_modifier(m: &Manifest, base: &str, name: &str, modifier: &str) -> Option<Result<Props, Option<String>>> {
    let (set, takes_modifier) = m.class(base)?;
    Some(match longest_root(m, name).filter(|_| takes_modifier) {
        Some(root) => with_modifier(m, root, known(m, set), modifier, base),
        None => Err(Some(format!("`{base}` does not take a modifier (`/{modifier}`)"))),
    })
}

/// `rounded`, `shadow/50`: a functional root on its own (`base`), where it is
/// one. `-bg-conic` is a root of its own, under its name with the `-`.
fn root_alone(m: &Manifest, base: &str, modifier: Option<&str>) -> Option<Result<Props, String>> {
    let f = m.functional.get(base)?;
    let alone = f.alone?;
    // A manifest of an earlier format doesn't say whether it takes one.
    let takes_modifier = f.modifier.is_some() || f.mod_ok.iter().any(|s| s == "alone");
    Some(match modifier {
        Some(md) if takes_modifier => {
            with_modifier(m, base, known(m, alone), md, base).map_err(Option::unwrap_or_default)
        }
        Some(md) => Err(format!("`{base}` does not take a modifier (`/{md}`)")),
        None => Ok(known(m, alone)),
    })
}

/// `root-value` or `root-value/modifier`, as [`resolve_value`] says of the value.
fn root_value(
    m: &Manifest,
    root: &str,
    value: &str,
    negative: bool,
    modifier: Option<&str>,
) -> Result<Props, Option<String>> {
    let f = &m.functional[root];
    let shapes = if negative { &f.neg } else { &f.bare };
    // `w-7/9`, `-top-1/2`: a fraction if the root takes one, otherwise a
    // modifier. `aspect-1.5/2`: one of multiples of 0.25.
    let number = |s: &str| matches!(bare_shape(s), Some("zero" | "int" | "quarter"));
    let fraction = modifier.and_then(|md| {
        if is_int(value) && is_int(md) {
            shapes.get("fraction")
        } else if number(value) && number(md) {
            shapes.get("ratio")
        } else {
            None
        }
    });
    if let Some(&set) = fraction {
        return Ok(known(m, set));
    }
    let props = resolve_value(m, root, f, value, negative)?;
    let Some(md) = modifier else { return Ok(props) };
    let sign = if negative { "-" } else { "" };
    if !value_takes_modifier(m, f, value) {
        return Err(Some(format!("`{sign}{root}-{value}` does not take a modifier")));
    }
    with_modifier(m, root, props, md, &format!("{sign}{root}-{value}"))
}

fn known(m: &Manifest, set: PropSet) -> Props {
    Props::Known(m.props(set).to_vec())
}

fn arbitrary_property(inner: &str) -> Result<Props, String> {
    let (prop, value) = inner
        .split_once(':')
        .ok_or_else(|| format!("arbitrary property `[{inner}]` needs the form `[property:value]`"))?;
    // Tailwind: a lowercase letter or `-` first (`[Color:red]` is nothing).
    let valid_name = prop.starts_with(|c: char| c == '-' || c.is_ascii_lowercase())
        && prop.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_' || !c.is_ascii());
    if !valid_name || value.is_empty() || !well_formed(value, false) {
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
    if let Some(inner) = value.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
        return arbitrary_value(m, root, f, inner, negative);
    }
    if let Some(inner) = value.strip_prefix('(').and_then(|v| v.strip_suffix(')')) {
        return variable_value(m, root, f, inner, negative);
    }
    let neg = if negative { "-" } else { "" };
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

/// [`resolve_value`] of `root-[inner]`.
fn arbitrary_value(
    m: &Manifest,
    root: &str,
    f: &Functional,
    inner: &str,
    negative: bool,
) -> Result<Props, Option<String>> {
    let neg = if negative { "-" } else { "" };
    let decoded = decode_arbitrary(inner);
    // `w-[]`, `w-[_]`, `w-[length:]`: Tailwind drops an arbitrary value with nothing in it.
    if type_hint(&decoded).map_or(&decoded[..], |hint| &decoded[hint.len() + 1..]).trim().is_empty() {
        return Err(Some(format!("`{neg}{root}-[{inner}]`: an arbitrary value can't be empty")));
    }
    if !well_formed(inner, false) {
        return Err(Some(format!(
            "`{neg}{root}-[{inner}]`: an arbitrary value can't have a `;`, a `}}` or a bracket that isn't paired"
        )));
    }
    // `w-[:10px]`: nothing since Tailwind 4.1.18, and never meant.
    if decoded.starts_with(':') {
        return Err(Some(format!("`{neg}{root}-[{inner}]`: there is no type before the `:`")));
    }
    if !negative {
        if let Some(hint) = type_hint(&decoded) {
            if let Some(s) = hinted(m, &f.arb_typed, hint) {
                return Ok(known(m, s));
            }
            if m.data_types.iter().any(|t| t == hint) {
                return Err(Some(format!("`{root}-` does not accept a `{hint}` value")));
            }
        }
    }
    // As the sample of its kind.
    let (samples, what) = if negative { (&f.neg_arb, String::new()) } else { (&f.arb, format!(" `{root}-`")) };
    if samples.is_empty() {
        return Err(None);
    }
    match sample_result(m, samples, &decoded) {
        Some(Some(set)) => Ok(known(m, set)),
        Some(None) => Err(Some(format!(
            "`{neg}{root}-[{inner}]`: Tailwind {} generates nothing for this{what} value",
            m.tailwind
        ))),
        None => Ok(Props::Unknown),
    }
}

/// [`resolve_value`] of `root-(inner)`.
fn variable_value(
    m: &Manifest,
    root: &str,
    f: &Functional,
    inner: &str,
    negative: bool,
) -> Result<Props, Option<String>> {
    let neg = if negative { "-" } else { "" };
    let var = if negative { f.neg.get("var").copied() } else { f.var };
    // `-flex-(…)`: no utility, whatever is in the parentheses.
    if negative && var.is_none() {
        return Err(None);
    }
    if inner.starts_with("--") {
        return var.map(|s| known(m, s)).ok_or(None);
    }
    // `bg-(color:--x)`
    match inner.split_once(':').filter(|(_, var)| var.starts_with("--")) {
        Some(("", _)) => Err(Some(format!("`{neg}{root}-({inner})`: there is no type before the `:`"))),
        // `-mt-(length:--x)`: a negative one is the same whatever the type.
        Some(_) if negative => var.map(|s| known(m, s)).ok_or(None),
        Some((hint, _)) => match hinted(m, &f.var_typed, hint) {
            Some(s) => Ok(known(m, s)),
            None if f.var.is_some() => Err(Some(format!("`{root}-` does not accept a `{hint}` variable"))),
            None => Err(None),
        },
        None => Err(Some(format!("`({inner})` must be a CSS variable, like `{neg}{root}-(--my-var)`"))),
    }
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

/// What a value with the type hint `hint` sets, given what the root's values
/// set by hint (`arb_typed`, `var_typed`). A hint that is no data type
/// (`font-[foo:3px]`) is `*` there: Tailwind takes the value as the root does
/// one that it can't tell the type of.
fn hinted(m: &Manifest, typed: &std::collections::HashMap<String, PropSet>, hint: &str) -> Option<PropSet> {
    let known_type = m.data_types.iter().any(|t| t == hint);
    typed.get(if known_type { hint } else { "*" }).copied()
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
    // `from-13%`
    if let Some(n) = value.strip_suffix('%') {
        return is_int(n).then_some("percent");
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

/// Whether an arbitrary value (what is between `[` and `]`) has nothing in
/// it: empty, or only `_` (spaces). Tailwind generates nothing for such a
/// value, a modifier or a variant, in any of its versions.
fn blank(inner: &str) -> bool {
    decode_arbitrary(inner).trim().is_empty()
}

fn is_digits(s: &str) -> bool {
    !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit())
}

/// An integer as Tailwind reads one: `0`, `13`, not `013`.
fn is_int(s: &str) -> bool {
    s == "0" || (is_digits(s) && !s.starts_with('0'))
}

/// Tailwind's check of what is between `[` and `]` (`isValidArbitrary`, as in
/// 4.3): the parentheses and brackets pair up, and no `;` or `}` is outside
/// them. `\` escapes the next character, and a string is passed over. In a
/// `selector` (a variant) there is no `{` either, and a string ends.
///
/// Before 4.3 Tailwind lets a `(` that isn't closed through (`w-[calc(1px]`),
/// into a declaration no browser reads. That is refused here whatever the
/// version.
fn well_formed(inner: &str, selector: bool) -> bool {
    let bytes = inner.as_bytes();
    let mut open: Vec<u8> = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            quote @ (b'\'' | b'"') => {
                i += 1;
                while i < bytes.len() && bytes[i] != quote {
                    i += if bytes[i] == b'\\' { 2 } else { 1 };
                }
                if selector && i >= bytes.len() {
                    return false;
                }
            }
            b'(' => open.push(b')'),
            b'[' => open.push(b']'),
            b'{' if selector => return false,
            close @ (b')' | b']' | b'}') => {
                if open.is_empty() {
                    return false;
                }
                if open.last() == Some(&close) {
                    open.pop();
                }
            }
            b';' if open.is_empty() => return false,
            _ => {}
        }
        i += 1;
    }
    open.is_empty()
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
    // A value with a type hint is like the first sample that sets the same.
    let sample_like = |set: PropSet| f.arb.iter().position(|s| *s == Some(set));
    let sample_takes = |index: Option<usize>| match index {
        Some(i) => f.arb_mod.get(i).copied().unwrap_or(false),
        None => true, // unverifiable: don't reject
    };
    if let Some(inner) = value.strip_prefix('[').and_then(|v| v.strip_suffix(']')) {
        let decoded = decode_arbitrary(inner);
        return sample_takes(match type_hint(&decoded).and_then(|hint| hinted(m, &f.arb_typed, hint)) {
            Some(set) => sample_like(set),
            None => sample_index(m, &decoded),
        });
    }
    if let Some(inner) = value.strip_prefix('(').and_then(|v| v.strip_suffix(')')) {
        let var_takes = f.mod_ok.iter().any(|s| s == "var");
        // `stroke-(length:--x)` is a width, `stroke-(--x)` a color.
        return match inner.split_once(':').and_then(|(hint, _)| hinted(m, &f.var_typed, hint)) {
            Some(set) if Some(set) != f.var => sample_takes(sample_like(set)),
            _ => var_takes,
        };
    }
    bare_shape(value).is_some_and(|shape| f.mod_ok.iter().any(|s| s == shape))
}

/// The utility's properties with `/modifier` applied, if what it is takes that
/// modifier: the modifiers of `root` are those of what sets `props` under it.
fn with_modifier(m: &Manifest, root: &str, props: Props, modifier: &str, base: &str) -> Result<Props, Option<String>> {
    let f = m.functional.get(root);
    let of = |md: &&Modifier| match &props {
        Props::Known(p) => md.of.is_some_and(|set| m.props(set) == &p[..]),
        // Unverifiable: any of them may be the one.
        Props::Unknown => true,
    };
    // A manifest of an earlier format has one for the root.
    let mut mds = f.into_iter().flat_map(|f| f.modifiers.iter().filter(of).chain(&f.modifier)).peekable();
    if mds.peek().is_none() {
        return Err(Some(format!("`{base}` does not take a modifier (`/{modifier}`)")));
    }
    let Some(md) = mds.find(|md| modifier_ok(md, modifier)) else {
        return Err(Some(format!("`{base}` does not accept the modifier `/{modifier}`")));
    };
    Ok(match (props, md.to) {
        (Props::Known(_), Some(to)) => known(m, to),
        (Props::Known(mut p), None) => {
            p.extend(md.adds.iter().cloned());
            p.sort();
            p.dedup();
            Props::Known(p)
        }
        (Props::Unknown, _) => Props::Unknown,
    })
}

/// Whether `modifier` (what follows the `/`) has a form that `md` takes.
fn modifier_ok(md: &Modifier, modifier: &str) -> bool {
    if let Some(inner) = modifier.strip_prefix('[').and_then(|md| md.strip_suffix(']')) {
        return md.arb && !blank(inner) && well_formed(inner, false);
    }
    if modifier.starts_with("(--") && modifier.ends_with(')') {
        return md.var;
    }
    // A color space, a container's name: Tailwind takes the word as it is.
    // (Since Tailwind 4.1.18 not one with a character that isn't ASCII.)
    let word =
        |c: char| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | '%') || (md.non_ascii && !c.is_ascii());
    if md.any_word && !modifier.is_empty() && modifier.chars().all(word) {
        return true;
    }
    match bare_shape(modifier) {
        Some("zero" | "int") => md.int,
        Some("quarter") => md.decimal,
        Some("decimal") => md.any_decimal,
        _ => md.named.iter().any(|n| n == modifier),
    }
}

// ---------------------------------------------------------------------------
// Variants

fn check_variant(m: &Manifest, v: &str) -> Result<(), String> {
    if let Some(rest) = v.strip_prefix('[') {
        return if rest.strip_suffix(']').is_some_and(arbitrary_selector_ok) {
            Ok(())
        } else {
            Err(format!("malformed arbitrary variant `{v}:`"))
        };
    }
    if variant_ok(m, v) {
        return Ok(());
    }
    // A variant after a compound variant that doesn't take it (`group-md:`,
    // `group-not-hover:`): no typo. With a name, the name may be what is wrong.
    if let Some((parent, child)) = variant_root(m, v).and_then(|p| Some((p, compound_child(p, v)?))) {
        if !v.contains('/') && variant_ok(m, child) {
            let below = variant_root(m, child).is_some_and(|c| c.kind == "compound");
            return Err(if below && m.version < NESTED_VARIANTS_VERSION {
                // What the generator of that format asked Tailwind says nothing of these.
                format!(
                    "unknown variant `{v}:`; tw-manifest.json has format version {}, which may lack a compound \
                     variant below another: regenerate it with `cargo tw manifest`",
                    m.version
                )
            } else {
                format!(
                    "unknown variant `{v}:`; `{child}:` is a variant, but Tailwind generates nothing for it after `{}-`",
                    parent.name
                )
            });
        }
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
        let Some(whole) = v.strip_prefix(info.name.as_str()).and_then(|r| r.strip_prefix(variant_sep(&info.name)))
        else {
            continue;
        };
        if whole.is_empty() {
            continue;
        }
        let (rest, label) = match segments(whole, '/').as_slice() {
            [r, l] => (*r, Some(*l)),
            _ => (whole, None),
        };
        if label.is_some_and(|l| l.is_empty()) {
            continue;
        }
        // A name that the variant doesn't take: nothing, or the name of the
        // variant after it (`not-group-hover/item`, in Tailwind 4.1.18 and later).
        let rest = match label {
            Some(_) if !info.named && !info.forwards_name => continue,
            Some(_) if !info.named => whole,
            _ => rest,
        };
        let ok = if info.kind == "compound" {
            child_variant_ok(m, info, rest)
        } else if let Some(inner) = rest.strip_prefix('[').and_then(|r| r.strip_suffix(']')) {
            info.arbitrary && arbitrary_variant_ok(inner) && (!info.attr || attr_selector_ok(&decode_arbitrary(inner)))
        } else {
            // What the generator asked about `é` goes for every character that is not ASCII.
            let bare_word = info.bare_word
                && !rest.contains(['[', ']', '(', ')'])
                && !rest.contains(|ch: char| info.bare_reject.contains(if ch.is_ascii() { ch } else { 'é' }));
            info.values.iter().any(|x| x == rest)
                || ((bare_word || (info.bare_number && is_digits(rest))) && (!info.attr || attr_selector_ok(rest)))
        };
        if ok {
            return true;
        }
    }
    false
}

/// What is between `[` and `]` in a variant: something, that is [`well_formed`].
fn arbitrary_variant_ok(inner: &str) -> bool {
    !blank(inner) && well_formed(inner, true)
}

/// A variant that is all `[…]` (`[&:hover]:`, the child in `group-[&:hover]:`):
/// Tailwind takes no at-rule with a `&` in it (`[@supports(selector(&:has(a)))]:`).
/// As the value of a variant it does (`supports-[@x&]:`).
fn arbitrary_selector_ok(inner: &str) -> bool {
    !(inner.starts_with('@') && inner.contains('&')) && arbitrary_variant_ok(inner)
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
    if !parent_takes(m, parent, child) {
        return false;
    }
    if child.starts_with('[') {
        return true;
    }
    // A compound child (`group-not-active`) with something that it can't be
    // wrapped with (`group-not-hover`) is nothing.
    variant_ok(m, child)
        && !variant_root(m, child)
            .is_some_and(|info| compound_child(info, child).is_some_and(|after| nested_reject(m, info, after)))
}

/// Whether `child` may follow `parent-`, given that `child` is a variant: by
/// its name, and if it is a compound variant, by what follows it too
/// (`group-not-active` as `group-active`, not `group-not-md`). Each variant in
/// `child` is looked at once here; [`variant_ok`] goes through them for each
/// compound variant before, which is the square of the depth in all.
fn parent_takes(m: &Manifest, parent: &VariantInfo, child: &str) -> bool {
    if let Some(rest) = child.strip_prefix('[') {
        return parent.arbitrary
            && rest.strip_suffix(']').is_some_and(arbitrary_selector_ok)
            && !(parent.arbitrary_rule_only && rest.starts_with('@'));
    }
    variant_root(m, child).is_some_and(|info| {
        parent.children.contains(&info.name)
            && compound_child(info, child).map_or(true, |after| parent_takes(m, parent, after))
    })
}

/// The variant `v` is a form of, by its name as registered (`hover`, `data`,
/// `group`, `@min`): the longest that fits.
fn variant_root<'a>(m: &'a Manifest, v: &str) -> Option<&'a VariantInfo> {
    m.variants
        .iter()
        .filter(|x| v == x.name || v.starts_with(&format!("{}{}", x.name, variant_sep(&x.name))))
        .max_by_key(|x| x.name.len())
}

/// What follows the name of the compound variant `info` in `v`: `active` in
/// `not-active`, without the name that `v` ends with (`hover` in `group-hover/item`).
fn compound_child<'a>(info: &VariantInfo, v: &'a str) -> Option<&'a str> {
    if info.kind != "compound" {
        return None;
    }
    let after = v.strip_prefix(info.name.as_str())?.strip_prefix('-')?;
    Some(segments(after, '/').first().copied().unwrap_or(after))
}

/// Whether `child`, which may follow `compound-` alone, may not when that
/// follows another compound variant: `hover` after `not-`, also behind the
/// compound variants in between (`group-not-group-hover`).
fn nested_reject(m: &Manifest, compound: &VariantInfo, child: &str) -> bool {
    match variant_root(m, child) {
        Some(info) => match compound_child(info, child) {
            Some(grandchild) => nested_reject(m, compound, grandchild),
            None => compound.nested_reject.contains(&info.name),
        },
        // `[…]`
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
    // The name: letters, digits, `_`, `-`, what is not ASCII, and `\` with the character it escapes.
    let mut name_end = value.len();
    let mut chars = value.char_indices();
    while let Some((i, c)) = chars.next() {
        if c == '\\' {
            chars.next();
        } else if !(c.is_ascii_alphanumeric() || c == '_' || c == '-' || !c.is_ascii()) {
            name_end = i;
            break;
        }
    }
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
pub(crate) fn pattern_matches(pat: &str, s: &str) -> bool {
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
        // By bytes: `i` can be inside a character (`content-['✓']`).
        let in_var = bytes[..i].ends_with(b"var(");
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

/// `root-[value]/modifier` in parts: `("bg", "#caedd5", "/50")`, the
/// modifier with its `/` (`""` without one).
pub(crate) fn arbitrary_parts(utility: &str) -> Option<(&str, &str, String)> {
    let (base, modifier) = split_modifier(utility);
    let open = base.find("-[")?;
    let value = base[open + 2..].strip_suffix(']')?;
    Some((&base[..open], value, modifier.map(|md| format!("/{md}")).unwrap_or_default()))
}

/// `bg-[#caedd5]` when `--success-200: #caedd5` exists.
fn hex_is_token(m: &Manifest, utility: &str) -> Option<String> {
    let (root, hex, modifier) = arbitrary_parts(utility)?;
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
        // Not a name that has nothing of the word left: `x:` is no typo of `*:`.
        .filter(|(d, n)| *d <= max && *d < word.chars().count().max(n.chars().count()))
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
