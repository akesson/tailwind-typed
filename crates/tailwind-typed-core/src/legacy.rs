//! What a manifest takes from a legacy stylesheet, as text: the manifest
//! records a hash of it, so the stylesheet can change (a source map, comments
//! and whitespace between rules, rules for classes Tailwind doesn't have)
//! without making the manifest stale.
//!
//! The generator computes the same text (`legacy-facts.mjs`, which mirrors
//! this file statement by statement; `tests/fixture/legacy-facts.json` holds
//! the cases both are tested with). It reads no more from the stylesheet than
//! is in here:
//!
//! ```text
//! rule <context>|<selectors>{<body>}   a rule for a class Tailwind has too
//! var <context>|<declaration>          every custom property declaration
//! reads <names>                        the custom properties read with var()
//! names <names>                        the classes that Tailwind may have
//! ```
//!
//! `<context>` is the at-rules and rules around it, each followed by `|`.
//! A class is one that a selector puts on an element, as the generator reads
//! selectors: not one inside `:not(…)`, and none inside `@keyframes`.

use std::collections::BTreeSet;

/// Blocks nested deeper than this are not read (the text is `None`).
const MAX_DEPTH: usize = 64;

fn is_space(b: u8) -> bool {
    matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0c)
}

/// The index after the string that starts at `i` (a quote); `None` if it doesn't end.
fn string_end(t: &[u8], i: usize) -> Option<usize> {
    let mut j = i + 1;
    while j < t.len() {
        if t[j] == b'\\' {
            j += 2;
        } else if t[j] == t[i] {
            return Some(j + 1);
        } else {
            j += 1;
        }
    }
    None
}

/// `css` without comments and with each run of whitespace as one space (none
/// at the ends). Strings, unquoted `url(…)` and escaped characters stay as
/// written. `None` if a string or `url(` doesn't end, or for an unquoted URL
/// with a quote or `(` in it (PostCSS and `statements` would read it differently).
fn canonical(css: &[u8]) -> Option<Vec<u8>> {
    let n = css.len();
    let mut out = Vec::with_capacity(n);
    let mut space = false;
    let put = |out: &mut Vec<u8>, space: &mut bool, from: usize, to: usize| {
        if *space && !out.is_empty() {
            out.push(b' ');
        }
        *space = false;
        out.extend_from_slice(&css[from..to]);
    };
    let mut i = 0;
    while i < n {
        let c = css[i];
        if is_space(c) {
            space = true;
            i += 1;
        } else if c == b'/' && css.get(i + 1) == Some(&b'*') {
            let end = css[i + 2..].windows(2).position(|w| w == b"*/");
            i = end.map_or(n, |at| i + 2 + at + 2);
            space = true;
        } else if c == b'"' || c == b'\'' {
            let end = string_end(css, i)?;
            put(&mut out, &mut space, i, end);
            i = end;
        } else if c == b'\\' {
            let end = (i + 2).min(n);
            put(&mut out, &mut space, i, end);
            i = end;
        } else if i + 4 <= n && css[i..i + 4].eq_ignore_ascii_case(b"url(") {
            let mut j = i + 4;
            while j < n && is_space(css[j]) {
                j += 1;
            }
            put(&mut out, &mut space, i, i + 4);
            if j < n && (css[j] == b'"' || css[j] == b'\'') {
                // A quoted URL is a string: read next.
                i = j;
            } else {
                let mut k = j;
                while k < n && css[k] != b')' {
                    if matches!(css[k], b'"' | b'\'' | b'(') {
                        return None;
                    }
                    k += if css[k] == b'\\' { 2 } else { 1 };
                }
                if k >= n {
                    return None;
                }
                out.extend_from_slice(&css[j..=k]);
                i = k + 1;
            }
        } else {
            put(&mut out, &mut space, i, i + 1);
            i += 1;
        }
    }
    Some(out)
}

/// `…;` or `… { … }` in canonical text: the range of the text before the `;`
/// or `{` (trimmed), and for a block where its `{` and `}` are, with what is
/// between them.
struct Statement {
    start: usize,
    end: usize,
    block: Option<(usize, usize, Vec<Statement>)>,
}

fn trim(t: &[u8], mut start: usize, mut end: usize) -> (usize, usize) {
    while start < end && t[start] == b' ' {
        start += 1;
    }
    while end > start && t[end - 1] == b' ' {
        end -= 1;
    }
    (start, end)
}

/// The statements of canonical text from `i` to the end of the block (its `}`,
/// or for `depth` 0 the end of the text), and where that is. `None` for text
/// that isn't balanced.
fn statements(t: &[u8], mut i: usize, depth: usize) -> Option<(Vec<Statement>, usize)> {
    if depth > MAX_DEPTH {
        return None;
    }
    let n = t.len();
    let mut out = Vec::new();
    let simple = |out: &mut Vec<Statement>, start: usize, end: usize| {
        let (start, end) = trim(t, start, end);
        if start < end {
            out.push(Statement { start, end, block: None });
        }
    };
    loop {
        let start = i;
        let mut parens = 0usize;
        while i < n {
            match t[i] {
                b'\\' => {
                    i += 2;
                    continue;
                }
                b'"' | b'\'' => {
                    i = string_end(t, i)?;
                    continue;
                }
                b'(' => parens += 1,
                b')' => parens = parens.saturating_sub(1),
                b'{' if parens == 0 && t[trim(t, start, i).0..].starts_with(b"--") => {
                    // `--x: { … } …`: the block is part of a custom property's value.
                    i = statements(t, i + 1, depth + 1)?.1 + 1;
                    continue;
                }
                b';' | b'{' | b'}' if parens == 0 => break,
                _ => {}
            }
            i += 1;
        }
        if i >= n {
            if depth > 0 || parens > 0 {
                return None;
            }
            simple(&mut out, start, n);
            return Some((out, n));
        }
        match t[i] {
            b';' => {
                simple(&mut out, start, i);
                i += 1;
            }
            b'{' => {
                let (inside, close) = statements(t, i + 1, depth + 1)?;
                let (start, end) = trim(t, start, i);
                out.push(Statement { start, end, block: Some((i, close, inside)) });
                i = close + 1;
            }
            _ => {
                if depth == 0 {
                    return None;
                }
                simple(&mut out, start, i);
                return Some((out, i));
            }
        }
    }
}

fn is_name(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b == b'_' || b == b'-' || b >= 0x80
}

/// The class names that a selector list puts on elements, as written (with
/// their escapes): not those inside `:not(…)` or in a string.
fn class_names(selectors: &[u8]) -> Vec<&[u8]> {
    let n = selectors.len();
    let mut out = Vec::new();
    let mut depth = 0usize; // open parentheses
    let mut not = 0usize; // the depth of the outermost open `:not(`; 0 outside one
    let mut i = 0;
    while i < n {
        match selectors[i] {
            b'\\' => i += 2,
            b'"' | b'\'' => i = string_end(selectors, i).unwrap_or(n),
            b'(' => {
                depth += 1;
                if not == 0 && selectors[..i].ends_with(b":not") {
                    not = depth;
                }
                i += 1;
            }
            b')' => {
                if not == depth {
                    not = 0;
                }
                depth = depth.saturating_sub(1);
                i += 1;
            }
            b'.' => {
                let mut j = i + 1;
                while j < n && (selectors[j] == b'\\' || is_name(selectors[j])) {
                    j += if selectors[j] == b'\\' { 2 } else { 1 };
                }
                let j = j.min(n);
                if j > i + 1 && not == 0 {
                    out.push(&selectors[i + 1..j]);
                }
                i = j.max(i + 1);
            }
            _ => i += 1,
        }
    }
    out
}

/// Whether `at_rule` (as in a context) is `@keyframes`, with or without a
/// vendor prefix: the generator's `/^@(-\w+-)?keyframes/`.
fn is_keyframes(at_rule: &[u8]) -> bool {
    let Some(name) = at_rule.strip_prefix(b"@") else { return false };
    let name = match name.strip_prefix(b"-") {
        Some(rest) => {
            let word = rest.iter().take_while(|b| b.is_ascii_alphanumeric() || **b == b'_').count();
            match rest.get(word) {
                Some(b'-') if word > 0 => &rest[word + 1..],
                _ => return false,
            }
        }
        None => name,
    };
    name.starts_with(b"keyframes")
}

struct Facts<'a, S, C> {
    /// Canonical text.
    t: &'a [u8],
    shared: S,
    candidate: C,
    out: Vec<u8>,
    names: BTreeSet<&'a [u8]>,
}

impl<'a, S: Fn(&str) -> bool, C: Fn(&str) -> bool> Facts<'a, S, C> {
    fn record(&mut self, kind: &[u8], context: &[&[u8]], parts: &[&[u8]]) {
        self.out.extend_from_slice(kind);
        self.out.push(b' ');
        for c in context {
            self.out.extend_from_slice(c);
            self.out.push(b'|');
        }
        for p in parts {
            self.out.extend_from_slice(p);
        }
        self.out.push(b'\n');
    }

    fn walk(&mut self, statements: &[Statement], context: &mut Vec<&'a [u8]>) {
        let t = self.t;
        for s in statements {
            let text = &t[s.start..s.end];
            let Some((open, close, inside)) = &s.block else {
                if text.starts_with(b"--") {
                    self.record(b"var", context, &[text]);
                }
                continue;
            };
            if !text.starts_with(b"@") && !context.iter().any(|c| is_keyframes(c)) {
                let mut kept = false;
                for name in class_names(text) {
                    // An escaped or non-ASCII name is not looked up: it counts.
                    let plain = std::str::from_utf8(name).ok().filter(|n| n.is_ascii() && !n.contains('\\'));
                    kept |= plain.map_or(true, &self.shared);
                    if plain.map_or(true, &self.candidate) {
                        self.names.insert(name);
                    }
                }
                if kept {
                    let (from, to) = trim(t, open + 1, *close);
                    self.record(b"rule", context, &[text, b"{", &t[from..to], b"}"]);
                }
            }
            context.push(text);
            self.walk(inside, context);
            context.pop();
        }
    }
}

/// The custom properties that canonical text reads with `var(…)`.
fn reads(t: &[u8]) -> BTreeSet<&[u8]> {
    let mut out = BTreeSet::new();
    let mut i = 0;
    while let Some(at) = t[i..].windows(4).position(|w| w == b"var(") {
        i += at + 4;
        let mut j = i;
        while j < t.len() && t[j] == b' ' {
            j += 1;
        }
        if !t[j..].starts_with(b"--") {
            continue;
        }
        let mut k = j + 2;
        while k < t.len() && (t[k].is_ascii_alphanumeric() || t[k] == b'_' || t[k] == b'-') {
            k += 1;
        }
        if k > j + 2 {
            out.insert(&t[j..k]);
        }
    }
    out
}

/// What a manifest takes from the legacy stylesheet `css`, as text (see the
/// module). `shared` says whether a class is one Tailwind has too: its rules
/// count in full. `candidate` says whether a class could be one: its name
/// counts, so a new such class is a change. `None` for a stylesheet that can't
/// be read this way (an unclosed block or string): only its bytes can be compared.
pub fn facts(css: &[u8], shared: impl Fn(&str) -> bool, candidate: impl Fn(&str) -> bool) -> Option<Vec<u8>> {
    let t = canonical(css)?;
    let (top, _) = statements(&t, 0, 0)?;
    let mut facts = Facts { t: &t, shared, candidate, out: Vec::new(), names: BTreeSet::new() };
    facts.walk(&top, &mut Vec::new());
    let Facts { mut out, names, .. } = facts;
    for (kind, list) in [(&b"reads"[..], reads(&t)), (b"names", names)] {
        out.extend_from_slice(kind);
        for name in list {
            out.push(b' ');
            out.extend_from_slice(name);
        }
        out.push(b'\n');
    }
    Some(out)
}
