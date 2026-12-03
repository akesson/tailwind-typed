//! Port of Tailwind v4.1.5's `inferDataType` predicates
//! (packages/tailwindcss/src/utils/infer-data-type.ts).
//!
//! These are CSS grammar checks, not utility tables. The checker never asks
//! "what does `bg-[3px]` do?" from this code: it computes the set of data
//! types a value satisfies (its *signature*) and looks up the generator's
//! probe of a sample value with the same signature. Tailwind picks a
//! utility's behaviour from that same set, so equal signatures mean equal
//! outcomes, whatever each utility's type preference order is.
//!
//! Quirks are kept on purpose (e.g. the ratio regex really is `s*/s*`,
//! because `\s` in a JS template literal is just `s`).

/// Splits on `sep` outside of (), [], {} and quotes; `\` escapes.
pub fn segments(input: &str, sep: char) -> Vec<&str> {
    let bytes = input.as_bytes();
    let mut stack: Vec<u8> = Vec::new();
    let mut parts = Vec::new();
    let mut start = 0;
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if stack.is_empty() && c == sep as u8 {
            parts.push(&input[start..i]);
            start = i + 1;
            i += 1;
            continue;
        }
        match c {
            b'\\' => i += 1,
            b'\'' | b'"' => {
                i += 1;
                while i < bytes.len() {
                    if bytes[i] == b'\\' {
                        i += 2;
                        continue;
                    }
                    if bytes[i] == c {
                        break;
                    }
                    i += 1;
                }
            }
            b'(' => stack.push(b')'),
            b'[' => stack.push(b']'),
            b'{' => stack.push(b'}'),
            b')' | b']' | b'}' if stack.last() == Some(&c) => {
                stack.pop();
            }
            _ => {}
        }
        i += 1;
    }
    parts.push(&input[start.min(input.len())..]);
    parts
}

const MATH_FNS: &[&str] = &[
    "calc", "min", "max", "clamp", "mod", "rem", "sin", "cos", "tan", "asin", "acos", "atan", "atan2", "pow", "sqrt",
    "hypot", "log", "exp", "round",
];

const NAMED_COLORS: &[&str] = &[
    "black",
    "silver",
    "gray",
    "white",
    "maroon",
    "red",
    "purple",
    "fuchsia",
    "green",
    "lime",
    "olive",
    "yellow",
    "navy",
    "blue",
    "teal",
    "aqua",
    "aliceblue",
    "antiquewhite",
    "aquamarine",
    "azure",
    "beige",
    "bisque",
    "blanchedalmond",
    "blueviolet",
    "brown",
    "burlywood",
    "cadetblue",
    "chartreuse",
    "chocolate",
    "coral",
    "cornflowerblue",
    "cornsilk",
    "crimson",
    "cyan",
    "darkblue",
    "darkcyan",
    "darkgoldenrod",
    "darkgray",
    "darkgreen",
    "darkgrey",
    "darkkhaki",
    "darkmagenta",
    "darkolivegreen",
    "darkorange",
    "darkorchid",
    "darkred",
    "darksalmon",
    "darkseagreen",
    "darkslateblue",
    "darkslategray",
    "darkslategrey",
    "darkturquoise",
    "darkviolet",
    "deeppink",
    "deepskyblue",
    "dimgray",
    "dimgrey",
    "dodgerblue",
    "firebrick",
    "floralwhite",
    "forestgreen",
    "gainsboro",
    "ghostwhite",
    "gold",
    "goldenrod",
    "greenyellow",
    "grey",
    "honeydew",
    "hotpink",
    "indianred",
    "indigo",
    "ivory",
    "khaki",
    "lavender",
    "lavenderblush",
    "lawngreen",
    "lemonchiffon",
    "lightblue",
    "lightcoral",
    "lightcyan",
    "lightgoldenrodyellow",
    "lightgray",
    "lightgreen",
    "lightgrey",
    "lightpink",
    "lightsalmon",
    "lightseagreen",
    "lightskyblue",
    "lightslategray",
    "lightslategrey",
    "lightsteelblue",
    "lightyellow",
    "limegreen",
    "linen",
    "magenta",
    "mediumaquamarine",
    "mediumblue",
    "mediumorchid",
    "mediumpurple",
    "mediumseagreen",
    "mediumslateblue",
    "mediumspringgreen",
    "mediumturquoise",
    "mediumvioletred",
    "midnightblue",
    "mintcream",
    "mistyrose",
    "moccasin",
    "navajowhite",
    "oldlace",
    "olivedrab",
    "orange",
    "orangered",
    "orchid",
    "palegoldenrod",
    "palegreen",
    "paleturquoise",
    "palevioletred",
    "papayawhip",
    "peachpuff",
    "peru",
    "pink",
    "plum",
    "powderblue",
    "rebeccapurple",
    "rosybrown",
    "royalblue",
    "saddlebrown",
    "salmon",
    "sandybrown",
    "seagreen",
    "seashell",
    "sienna",
    "skyblue",
    "slateblue",
    "slategray",
    "slategrey",
    "snow",
    "springgreen",
    "steelblue",
    "tan",
    "thistle",
    "tomato",
    "turquoise",
    "violet",
    "wheat",
    "whitesmoke",
    "yellowgreen",
    "transparent",
    "currentcolor",
    "canvas",
    "canvastext",
    "linktext",
    "visitedtext",
    "activetext",
    "buttonface",
    "buttontext",
    "buttonborder",
    "field",
    "fieldtext",
    "highlight",
    "highlighttext",
    "selecteditem",
    "selecteditemtext",
    "mark",
    "marktext",
    "graytext",
    "accentcolor",
    "accentcolortext",
];

const LENGTH_UNITS: &[&str] = &[
    "cm", "mm", "Q", "in", "pc", "pt", "px", "em", "ex", "ch", "rem", "lh", "rlh", "vw", "vh", "vmin", "vmax", "vb",
    "vi", "svw", "svh", "lvw", "lvh", "dvw", "dvh", "cqw", "cqh", "cqi", "cqb", "cqmin", "cqmax",
];

/// Length of the longest prefix matching `[+-]?\d*\.?\d+(?:[eE][+-]?\d+)?`, regex-style
/// (backtracks over the optional `.`), or `None`.
fn number_prefix(s: &str) -> Option<usize> {
    let b = s.as_bytes();
    let mut i = 0;
    if i < b.len() && (b[i] == b'+' || b[i] == b'-') {
        i += 1;
    }
    let int_start = i;
    while i < b.len() && b[i].is_ascii_digit() {
        i += 1;
    }
    let int_digits = i - int_start;
    let mut end = None;
    if i < b.len() && b[i] == b'.' {
        let mut j = i + 1;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j > i + 1 {
            end = Some(j);
        }
    }
    let mut end = match end {
        Some(e) => e,
        None if int_digits > 0 => i,
        None => return None,
    };
    if end < b.len() && (b[end] == b'e' || b[end] == b'E') {
        let mut j = end + 1;
        if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
            j += 1;
        }
        let ds = j;
        while j < b.len() && b[j].is_ascii_digit() {
            j += 1;
        }
        if j > ds {
            end = j;
        }
    }
    Some(end)
}

fn is_number_lit(s: &str) -> bool {
    number_prefix(s) == Some(s.len())
}

/// `^NUM(suffix)$` for one of `suffixes`.
fn number_with(s: &str, suffixes: &[&str]) -> bool {
    // The number regex is greedy but may give back an exponent: `1em` is 1 + em.
    for &suf in suffixes {
        if let Some(num) = s.strip_suffix(suf) {
            if is_number_lit(num) {
                return true;
            }
        }
    }
    false
}

pub fn is_math(s: &str) -> bool {
    s.contains('(') && MATH_FNS.iter().any(|f| s.contains(&format!("{f}(")))
}

pub fn is_color(s: &str) -> bool {
    if s.starts_with('#') {
        return true;
    }
    let lower = s.to_ascii_lowercase();
    const FNS: &[&str] = &[
        "rgb(",
        "rgba(",
        "hsl(",
        "hsla(",
        "hwb(",
        "color(",
        "lab(",
        "lch(",
        "oklab(",
        "oklch(",
        "light-dark(",
        "color-mix(",
    ];
    FNS.iter().any(|f| lower.starts_with(f)) || NAMED_COLORS.contains(&lower.as_str())
}

pub fn is_number(s: &str) -> bool {
    is_number_lit(s) || is_math(s)
}

pub fn is_percentage(s: &str) -> bool {
    number_with(s, &["%"]) || is_math(s)
}

pub fn is_ratio(s: &str) -> bool {
    // ^NUM s*/s* NUM$  (literal `s`, see module docs)
    if is_math(s) {
        return true;
    }
    let Some(a) = number_prefix(s) else { return false };
    let rest = s[a..].trim_start_matches('s');
    let Some(rest) = rest.strip_prefix('/') else { return false };
    is_number_lit(rest.trim_start_matches('s'))
}

pub fn is_length(s: &str) -> bool {
    number_with(s, LENGTH_UNITS) || is_math(s)
}

pub fn is_url(s: &str) -> bool {
    s.starts_with("url(") && s.ends_with(')')
}

pub fn is_line_width(s: &str) -> bool {
    segments(s, ' ').iter().all(|p| is_length(p) || is_number(p) || matches!(*p, "thin" | "medium" | "thick"))
}

pub fn is_image(s: &str) -> bool {
    let mut count = 0;
    for part in segments(s, ',') {
        if part.starts_with("var(") {
            continue;
        }
        let gradient = ["", "repeating-"]
            .iter()
            .any(|r| ["conic", "linear", "radial"].iter().any(|g| part.starts_with(&format!("{r}{g}-gradient("))));
        let fun = ["element(", "image(", "cross-fade(", "image-set("].iter().any(|f| part.starts_with(f));
        if is_url(part) || gradient || fun {
            count += 1;
            continue;
        }
        return false;
    }
    count > 0
}

pub fn is_generic_name(s: &str) -> bool {
    matches!(
        s,
        "serif"
            | "sans-serif"
            | "monospace"
            | "cursive"
            | "fantasy"
            | "system-ui"
            | "ui-serif"
            | "ui-sans-serif"
            | "ui-monospace"
            | "ui-rounded"
            | "math"
            | "emoji"
            | "fangsong"
    )
}

pub fn is_family_name(s: &str) -> bool {
    let mut count = 0;
    for part in segments(s, ',') {
        if part.as_bytes().first().is_some_and(u8::is_ascii_digit) {
            return false;
        }
        if !part.starts_with("var(") {
            count += 1;
        }
    }
    count > 0
}

pub fn is_absolute_size(s: &str) -> bool {
    matches!(s, "xx-small" | "x-small" | "small" | "medium" | "large" | "x-large" | "xx-large" | "xxx-large")
}

pub fn is_relative_size(s: &str) -> bool {
    matches!(s, "larger" | "smaller")
}

pub fn is_angle(s: &str) -> bool {
    number_with(s, &["deg", "rad", "grad", "turn"])
}

pub fn is_vector(s: &str) -> bool {
    // ^NUM +NUM +NUM$
    let parts: Vec<&str> = s.split(' ').filter(|p| !p.is_empty()).collect();
    parts.len() == 3 && !s.starts_with(' ') && !s.ends_with(' ') && parts.iter().all(|p| is_number_lit(p))
}

pub fn is_position(s: &str) -> bool {
    let mut count = 0;
    for part in segments(s, ' ') {
        if matches!(part, "center" | "top" | "right" | "bottom" | "left") {
            count += 1;
            continue;
        }
        if part.starts_with("var(") {
            continue;
        }
        if is_length(part) || is_percentage(part) {
            count += 1;
            continue;
        }
        return false;
    }
    count > 0
}

pub fn is_bg_size(s: &str) -> bool {
    let mut count = 0;
    for part in segments(s, ',') {
        if part == "cover" || part == "contain" {
            count += 1;
            continue;
        }
        let values = segments(part, ' ');
        if values.len() != 1 && values.len() != 2 {
            return false;
        }
        if values.iter().all(|v| *v == "auto" || is_length(v) || is_percentage(v)) {
            count += 1;
        }
    }
    count > 0
}

pub fn is_integer(s: &str) -> bool {
    s == "0" || (!s.is_empty() && !s.starts_with('0') && s.bytes().all(|b| b.is_ascii_digit()) && s.len() < 16)
}

/// Whether `value` satisfies the named Tailwind data type.
pub fn is_type(ty: &str, value: &str) -> bool {
    match ty {
        "color" => is_color(value),
        "length" => is_length(value),
        "percentage" => is_percentage(value),
        "ratio" => is_ratio(value),
        "number" => is_number(value),
        "integer" => is_integer(value),
        "url" => is_url(value),
        "position" => is_position(value),
        "bg-size" => is_bg_size(value),
        "line-width" => is_line_width(value),
        "image" => is_image(value),
        "family-name" => is_family_name(value),
        "generic-name" => is_generic_name(value),
        "absolute-size" => is_absolute_size(value),
        "relative-size" => is_relative_size(value),
        "angle" => is_angle(value),
        "vector" => is_vector(value),
        _ => false,
    }
}

/// The set of data types (bit i = `types[i]`) a decoded arbitrary value
/// satisfies. Values starting with `var(` have no type in Tailwind: the
/// utility falls back to its default, so they get a signature of their own.
pub fn signature(types: &[String], value: &str) -> u64 {
    if value.starts_with("var(") {
        return 1 << 63;
    }
    types.iter().enumerate().fold(0, |acc, (i, t)| if is_type(t, value) { acc | (1 << i) } else { acc })
}

/// Tailwind's arbitrary-value decoding: `_` is a space (`\_` a literal `_`),
/// except inside `url(...)`.
pub fn decode_arbitrary(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    let mut chars = value.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        if c == '\\' && value[i + 1..].starts_with('_') {
            out.push('_');
            chars.next();
        } else if c == '_' && !inside_url(value, i) {
            out.push(' ');
        } else {
            out.push(c);
        }
    }
    out
}

fn inside_url(value: &str, pos: usize) -> bool {
    match value[..pos].rfind("url(") {
        Some(start) => !value[start..pos].contains(')'),
        None => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn predicates_match_tailwind_quirks() {
        assert!(is_length("3px") && is_length("-2px") && is_length("1.5rem") && is_length("calc(1px + 2px)"));
        assert!(!is_length("3") && !is_length("px"));
        assert!(is_color("#caedd5") && is_color("rgb(1 2 3)") && is_color("Red") && !is_color("redd"));
        assert!(is_family_name("#caedd5"), "Tailwind: anything not starting with a digit");
        assert!(!is_family_name("3px"));
        assert!(is_ratio("16/9") && is_ratio("16sss/9") && !is_ratio("16 / 9"));
        assert!(is_number(".5") && is_number("1e3") && is_number("-1") && !is_number("1."));
        assert!(is_integer("0") && is_integer("13") && !is_integer("013") && !is_integer("-1"));
        assert!(is_image("url(a.png)") && is_image("linear-gradient(red, blue)") && !is_image("red"));
        assert!(is_position("top left") && is_position("50% 3px") && !is_position("red"));
        assert!(is_bg_size("cover") && is_bg_size("auto 3px") && !is_bg_size("a b c"));
        assert!(is_vector("1 0 0") && !is_vector("1 0"));
        assert!(is_angle("45deg") && !is_angle("45"));
    }

    #[test]
    fn decodes_underscores() {
        assert_eq!(decode_arbitrary("1px_solid_red"), "1px solid red");
        assert_eq!(decode_arbitrary(r"a\_b"), "a_b");
        assert_eq!(decode_arbitrary("url(a_b.png)_x"), "url(a_b.png) x");
    }
}
