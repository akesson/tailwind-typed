//! The `tw-manifest.json` model, written by `crates/cargo-tw/generator/tw-manifest.mjs`.

use serde::Deserialize;
use std::collections::{BTreeMap, HashMap, HashSet};

pub const MANIFEST_VERSION: u32 = 6;
/// The oldest format version read. Version 5 is version 6 where no compound
/// variant has `not` among its `children`, and without `nested_reject`,
/// `arbitrary_rule_only` and `forwards_name`: a reader of version 5 takes
/// `children` for all there is to ask, and would take `group-not-hover:`.
/// Version 4 is version 5 with one `modifier`
/// for a root (whatever of it takes one) where 5 has `modifiers`, and without
/// what a newer generator asks Tailwind as well: its checks are those of the
/// release that generated it. Version 3 is version 4 without `legacy` and
/// `shared_classes` (a legacy stylesheet is in `inputs`, by its bytes).
const OLDEST_MANIFEST_VERSION: u32 = 3;
/// The first format version that says what a compound variant takes below another.
pub(crate) const NESTED_VARIANTS_VERSION: u32 = 6;

/// The manifest's default file name.
pub const MANIFEST_FILE: &str = "tw-manifest.json";

/// Index into [`Manifest::prop_sets`].
pub type PropSet = u32;

#[derive(Debug, Deserialize)]
pub struct Manifest {
    pub(crate) version: u32,
    pub tailwind: String,
    pub bans: Bans,
    /// Tailwind's data-type names, in the order the generator probed them.
    pub data_types: Vec<String>,
    /// Values probed as `root-[sample]`; `Functional::arb[i]` is the answer for sample `i`.
    pub arb_samples: Vec<String>,
    /// Sorted property keys a utility sets (`padding`, `:where(& > :not(:last-child)){margin-inline-start}`).
    pub prop_sets: Vec<Vec<String>>,
    /// Every class Tailwind's `getClassList()` reports: `PropSet * 2 + takes_modifier`.
    /// Use [`Manifest::class`].
    pub classes: HashMap<String, u32>,
    /// Functional utility roots (`p`, `bg`, `border-t`) and the value shapes they accept.
    pub functional: HashMap<String, Functional>,
    /// The modifier an arbitrary property takes: `[color:red]/50`.
    #[serde(default)]
    pub property_modifier: Option<Modifier>,
    pub variants: Vec<VariantInfo>,
    /// CSS custom properties defined by `@theme` or the legacy CSS. `None` when
    /// defined only on some element, so the value depends on context.
    pub vars: HashMap<String, Option<String>>,
    /// The `vars` with a value that are given another one somewhere (under a
    /// selector, in a media query, in a later rule): the value is not the one
    /// every element has. `None` in a manifest of a generator that doesn't
    /// say (0.2.3 and older).
    #[serde(default)]
    pub vars_overridden: Option<HashSet<String>>,
    /// Patterns for variables defined outside CSS (inline styles). Trailing `*` = prefix.
    pub extra_vars: Vec<String>,
    /// Functional root → the value each of its named classes sets, where an
    /// arbitrary value of the root sets the same properties to the value as
    /// written (`tracking` → `0.0125rem` is `tracking-1`). Empty in a manifest
    /// of a generator that doesn't say (0.2.4 and older).
    #[serde(default)]
    pub canonical: HashMap<String, Canonical>,
    /// Class name → why using it is unsafe given the legacy CSS (a `tw!` error).
    pub collisions: HashMap<String, String>,
    /// Class name → legacy elements Tailwind's rule already styles, because
    /// the sources spell the class outside `tw!`. Repo-level, not a `tw!` error.
    pub emission: HashMap<String, String>,
    /// Legacy classes accepted in `tw!` literals (config `allow_legacy_classes`).
    pub legacy_classes: HashSet<String>,
    /// The config the manifest was generated from: its path relative to the
    /// manifest, and the fields the manifest depends on as they were (`null`
    /// when unset). Other fields (`lint`, `inline`) don't make it stale.
    #[serde(default)]
    pub config: Option<ConfigInput>,
    /// Project files the manifest was generated from, relative to the manifest
    /// (`/`-separated), with their [`content_hash`] at generation time.
    pub inputs: BTreeMap<String, String>,
    /// Legacy stylesheets the manifest was generated from, relative to the
    /// manifest, each with the hash of what the manifest takes from it
    /// ([`Manifest::legacy_digest`]): other changes to them don't make it
    /// stale. One that the generator couldn't read that way has `bytes:` and
    /// its [`content_hash`]. (A legacy stylesheet that Tailwind's input
    /// imports too is in `inputs`.)
    #[serde(default)]
    pub legacy: BTreeMap<String, String>,
    /// The classes in the legacy stylesheets that Tailwind has too.
    #[serde(default)]
    pub shared_classes: HashSet<String>,
    #[serde(skip)]
    sample_signatures: std::sync::OnceLock<Vec<u64>>,
}

/// What the named classes of one functional root set: see [`Manifest::canonical`].
#[derive(Debug, Default, Deserialize)]
pub struct Canonical {
    /// A value (`0.0125rem`, `500`) → the classes that set it.
    #[serde(default)]
    pub values: BTreeMap<String, Vec<String>>,
    /// What a bare number of the root is a multiple of (`h-13` is 13 × `0.25rem`).
    /// Its multiples are not in `values`.
    #[serde(default)]
    pub step: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct ConfigInput {
    pub path: String,
    pub fields: serde_json::Map<String, serde_json::Value>,
}

#[derive(Debug, Default, Deserialize)]
pub struct Bans {
    /// Variant name → reason. Also matches the variant inside compounds (`group-hover`).
    #[serde(default)]
    pub variants: HashMap<String, String>,
    /// Utility (exact, or prefix ending in `*`) → reason.
    #[serde(default)]
    pub utilities: HashMap<String, String>,
}

#[derive(Debug, Deserialize)]
pub struct Functional {
    /// Bare value shapes (`int`, `zero`, `quarter`, `decimal`, `fraction`, `percent`, `ratio`) → properties.
    #[serde(default)]
    pub bare: HashMap<String, PropSet>,
    /// Same shapes with a leading `-`, plus `var` (`-mt-(--x)`).
    #[serde(default)]
    pub neg: HashMap<String, PropSet>,
    /// Parallel to [`Manifest::arb_samples`].
    #[serde(default)]
    pub arb: Vec<Option<PropSet>>,
    /// `root-[type:var(--x)]` per data type.
    #[serde(default)]
    pub arb_typed: HashMap<String, PropSet>,
    /// `root-(type:--x)` per data type.
    #[serde(default)]
    pub var_typed: HashMap<String, PropSet>,
    /// `-root-[sample]`, parallel to [`Manifest::arb_samples`].
    #[serde(default)]
    pub neg_arb: Vec<Option<PropSet>>,
    /// `root-(--x)`.
    pub var: Option<PropSet>,
    /// The root on its own (`rounded`), when not in `classes`.
    pub alone: Option<PropSet>,
    /// Bare shapes (and `var`, and `alone`: the root on its own) that accept a `/modifier`.
    #[serde(default)]
    pub mod_ok: Vec<String>,
    /// Whether `root-[sample]/50` is valid, parallel to [`Manifest::arb_samples`].
    #[serde(default)]
    pub arb_mod: Vec<bool>,
    /// Versions 3 and 4: the modifiers of the root, whatever of it takes one.
    pub modifier: Option<Modifier>,
    /// The modifiers of what takes one under this root, for each set of
    /// properties that sets ([`Modifier::of`]): `shadow-md/50` is an alpha,
    /// `shadow-red-500/50` an opacity.
    #[serde(default)]
    pub modifiers: Vec<Modifier>,
}

/// The `/modifier` forms a class takes.
#[derive(Debug, Deserialize)]
pub struct Modifier {
    /// What the classes this is about set without a modifier.
    pub of: Option<PropSet>,
    /// What they set with one, where that differs (`text-[3px]/6` also sets `line-height`).
    pub to: Option<PropSet>,
    /// `/37`
    pub int: bool,
    /// `/37.5`: a multiple of 0.25.
    pub decimal: bool,
    /// `/37.3`
    #[serde(default)]
    pub any_decimal: bool,
    /// `/[0.3]`
    pub arb: bool,
    /// `/(--x)`
    pub var: bool,
    /// Any word: `bg-linear-to-r/oklch`, `@container/sidebar`.
    #[serde(default)]
    pub any_word: bool,
    /// With `any_word`: also a word with characters that are not ASCII
    /// (`@container/menü`, before Tailwind 4.1.18).
    #[serde(default)]
    pub non_ascii: bool,
    pub named: Vec<String>,
    /// Versions 3 and 4: the property keys a modifier adds.
    #[serde(default)]
    pub adds: Vec<String>,
}

#[derive(Debug, Deserialize)]
pub struct VariantInfo {
    pub name: String,
    /// `static`, `functional`, `compound` or `arbitrary`.
    pub kind: String,
    pub values: Vec<String>,
    pub arbitrary: bool,
    #[serde(default)]
    pub bare_word: bool,
    #[serde(default)]
    pub bare_number: bool,
    /// Characters a bare word may not contain (Tailwind 4.1.5 accepts
    /// `supports-a!b`, later versions reject `!`, `@`, `#` and more).
    pub bare_reject: String,
    /// The value must form a valid attribute selector (`data-*`, `aria-*` in Tailwind 4.3).
    pub attr: bool,
    #[serde(default)]
    pub named: bool,
    /// For compound variants that take no name: a name after one is the name
    /// of the variant that follows (`not-group-hover/item`).
    #[serde(default)]
    pub forwards_name: bool,
    /// For compound variants: `[…]` after `name-` must be a selector, not an
    /// at-rule (`group-[@media_print]` is nothing, `not-[@media_print]` is something).
    #[serde(default)]
    pub arbitrary_rule_only: bool,
    /// For compound variants: the variants allowed after `name-`.
    #[serde(default)]
    pub children: Vec<String>,
    /// For compound variants: the children that are not allowed once `name-`
    /// itself follows a compound variant, although that one takes each of
    /// them alone. `hover` for `not`: `not-hover` and `group-hover` are
    /// something, `group-not-hover` is nothing.
    #[serde(default)]
    pub nested_reject: Vec<String>,
}

impl Manifest {
    pub fn from_json(json: &str) -> Result<Manifest, String> {
        #[derive(Deserialize)]
        struct Version {
            version: u32,
        }
        // One full parse; the version-only parse runs just to explain a failure,
        // so an old/new manifest gives a version message, not a missing field.
        let parsed = serde_json::from_str::<Manifest>(json);
        let version = match &parsed {
            Ok(m) => m.version,
            Err(_) => serde_json::from_str::<Version>(json).map_or(MANIFEST_VERSION, |v| v.version),
        };
        if !(OLDEST_MANIFEST_VERSION..=MANIFEST_VERSION).contains(&version) {
            return Err(format!(
                "tw-manifest.json has format version {version}, this tailwind-typed reads version {MANIFEST_VERSION}; \
                 regenerate it with `cargo tw manifest` from the same tailwind-typed release"
            ));
        }
        parsed.map_err(|e| format!("invalid tw-manifest.json: {e}"))
    }

    /// Type signature of each of [`Manifest::arb_samples`].
    pub fn sample_signatures(&self) -> &[u64] {
        self.sample_signatures.get_or_init(|| {
            self.arb_samples
                .iter()
                .map(|s| crate::datatype::signature(&self.data_types, &crate::datatype::decode_arbitrary(s)))
                .collect()
        })
    }

    /// A listed class: what it sets, and whether it takes a modifier.
    pub fn class(&self, name: &str) -> Option<(PropSet, bool)> {
        self.classes.get(name).map(|&v| (v / 2, v % 2 == 1))
    }

    pub fn props(&self, set: PropSet) -> &[String] {
        &self.prop_sets[set as usize]
    }

    /// The sources the manifest was generated from (the config and the
    /// inputs), relative to the manifest's directory.
    pub fn source_paths(&self) -> impl Iterator<Item = &str> {
        self.config.iter().map(|c| c.path.as_str()).chain(self.inputs.keys().map(String::as_str))
    }

    /// Every file the manifest was generated from (the sources and the
    /// legacy stylesheets), relative to the manifest's directory.
    pub fn input_paths(&self) -> impl Iterator<Item = &str> {
        self.source_paths().chain(self.legacy.keys().map(String::as_str))
    }

    /// Whether `name` could be a class Tailwind generates: a listed class, or
    /// one that starts with a functional root. As the generator's `mayBeClass`.
    fn may_be_class(&self, name: &str) -> bool {
        let base = name.strip_prefix('-').unwrap_or(name);
        self.classes.contains_key(name)
            || self.functional.contains_key(base)
            || base.match_indices('-').any(|(i, _)| self.functional.contains_key(&base[..i]))
    }

    /// The hash of what this manifest takes from the legacy stylesheet `css`
    /// ([`crate::legacy::facts`]): the rules of the classes Tailwind has too,
    /// the custom properties, and the names of the classes Tailwind may have
    /// (every class, when legacy classes are allowed in `tw!`). `None` for a
    /// stylesheet that can't be read.
    pub fn legacy_digest(&self, css: &[u8]) -> Option<String> {
        let allowed = self.config.as_ref().and_then(|c| c.fields.get("allow_legacy_classes"));
        let all = allowed.is_some_and(|v| !v.is_null() && v != &serde_json::Value::Bool(false));
        let facts = crate::legacy::facts(css, |n| self.shared_classes.contains(n), |n| all || self.may_be_class(n))?;
        Some(content_hash(&facts))
    }

    /// The sources ([`Manifest::source_paths`]) that changed since the
    /// manifest was generated (for the config, one of its recorded fields),
    /// given the manifest's directory. Missing files are not reported.
    ///
    /// What the macros report. Not the legacy stylesheets: one may be the
    /// output of a build script that has yet to run when a crate is compiled,
    /// and is then missing or the one of an earlier build, so only
    /// `cargo tw` says whether the manifest is the one for them
    /// ([`Manifest::stale_inputs`]). (One that is in `inputs` is a source:
    /// Tailwind's input imports it too, or the manifest is of a generator
    /// before 0.2.2.)
    pub fn stale_sources(&self, dir: &std::path::Path) -> Vec<&str> {
        let config = self.config.iter().filter(|c| {
            let Ok(text) = std::fs::read_to_string(dir.join(&c.path)) else { return false };
            let Ok(serde_json::Value::Object(now)) = serde_json::from_str(&text) else { return true };
            c.fields.iter().any(|(k, v)| now.get(k).unwrap_or(&serde_json::Value::Null) != v)
        });
        let files = self
            .inputs
            .iter()
            .filter(|(rel, hash)| std::fs::read(dir.join(rel)).is_ok_and(|b| content_hash(&b) != **hash));
        config.map(|c| c.path.as_str()).chain(files.map(|(rel, _)| rel.as_str())).collect()
    }

    /// Inputs that changed since the manifest was generated: the sources
    /// ([`Manifest::stale_sources`]) and the legacy stylesheets (what the
    /// manifest takes from one), given the manifest's directory. Missing
    /// files are not reported: a legacy stylesheet may be a build output
    /// that doesn't exist yet.
    pub fn stale_inputs(&self, dir: &std::path::Path) -> Vec<&str> {
        let legacy = self.legacy.iter().filter(|(rel, digest)| {
            std::fs::read(dir.join(rel)).is_ok_and(|b| match digest.strip_prefix("bytes:") {
                Some(hash) => content_hash(&b) != hash,
                None => self.legacy_digest(&b).as_ref() != Some(*digest),
            })
        });
        let mut stale = self.stale_sources(dir);
        stale.extend(legacy.map(|(rel, _)| rel.as_str()));
        stale
    }
}

/// FNV-1a (32 bit) of `bytes` with every CRLF read as LF, as 8 hex digits: the
/// generator's hash of a manifest input (a checkout with other line endings is
/// the same input).
pub fn content_hash(bytes: &[u8]) -> String {
    let mut h: u32 = 0x811c_9dc5;
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'\r' && bytes.get(i + 1) == Some(&b'\n') {
            continue;
        }
        h = (h ^ u32::from(b)).wrapping_mul(0x0100_0193);
    }
    format!("{h:08x}")
}
