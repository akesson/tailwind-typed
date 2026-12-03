# tailwind-typed

Tailwind v4 classes checked at compile time, against *your* Tailwind setup.

```rust
use tailwind_typed::{tw, tw_fmt, unchecked, Tw, TwVariant};

const BADGE: Tw = tw!("inline-flex items-center gap-(--space-100) px-(--space-200)");

#[derive(TwVariant, Clone, Copy, PartialEq)]
enum Size {
    #[tw("size-4")] Small,
    #[tw("size-6")] Large,
}

rsx! {
    span { class: BADGE, {text} }                                  // `dioxus` feature
    span { class: tw_fmt!("{BADGE} bg-(--surface-raised) {size}"), {text} }
}
```

- `tw!("…")` checks the literal and expands to a `Tw` constant (whitespace collapsed; `.as_str()`,
  `Display`). Only the macros create a `Tw`, so holding one means the classes passed the check.
- `#[derive(TwVariant)]` checks one literal per variant of a unit-only enum. `size.tw()` returns the
  variant's `Tw`. It replaces hand-written `match self { Small => "size-4", … }` methods.
- `tw_fmt!("…")` checks its literal classes and expands to a `String`. Every `{…}` must stand for whole
  classes separated by spaces (`p-{n}` is an error) and be a checked class list:

  | Placeholder value | Example |
  |---|---|
  | a `Tw` | `{BASE}`, `{item.bg_class()}` returning `Tw` |
  | a `TwVariant` enum | `{size}`, `{Size::Small}` |
  | an `Option` of those, `None` adds nothing | `{}` with `full.then_some(W_FULL)` |
  | a string from elsewhere, explicitly | `{}` with `unchecked(&props.class)` |

  A plain `&str` or `String` is a compile error (`` `String` is not a checked class list ``).
  Placeholders may be any expression (`{item.bg_class()}`), `{}`/`{0}` take arguments as in `format!`.
  An expression containing string literals needs a raw string (`tw_fmt!(r#"…"#)`) or a positional
  argument.

**Conflicts across parts.** `tw_fmt!` also checks the literal against the parts, and parts against
each other, where the classes are known at compile time:

```rust
const BASE: Tw = tw!("flex p-4");
tw_fmt!("{BASE} p-2")
// error: `p-2` conflicts with a class in `{BASE}`: both set `padding`; which one wins depends on stylesheet order

#[derive(TwVariant)] enum Size { #[tw("px-2")] Small, #[tw("px-4 h-8")] Large }
tw_fmt!("px-3 {size}")
// error: `px-3` conflicts with a class `{size}` can hold: both set `padding-inline`; …
```

- A `const` placeholder (a path ending in an `UPPER_CASE` name, like `{BASE}` or `{styles::CARD}`) is
  checked by value, already in `cargo check` and rust-analyzer. Such a const must be a `Tw` or a
  `TwVariant` value (an `Option<Tw>` const is a compile error; bind it to a lowercase name first: `let maybe = MAYBE;`). For
  `{Self::CARD}` and `{T::CLS}` the value check runs in a full build only.
- A `TwVariant` placeholder is checked against every variant its type can hold. The macro doesn't know
  the type, only the compiler does, so this check runs when the code is built (`cargo build`,
  `dx serve`), not in `cargo check`.
- Any other `Tw` value (`{item.bg_class()}`, a `let`) and `unchecked(…)` take no part in conflict
  checks: their classes are only known at runtime.

rsx merges several `class:` attributes only when all of them are plain format literals, so put
conditional parts into the one `tw_fmt!`: `tw_fmt!("{BASE} {}", full.then_some(W_FULL))`.

All three fail to compile when a class:

| Problem | Example | Error |
|---|---|---|
| Tailwind generates nothing for it | `font-medum` | unknown utility …; did you mean `font-medium`? |
| unknown or banned variant | `hovr:p-2`, `hover:` | unknown variant / banned in this project |
| legacy CSS class of the same name differs | `font-medium` | legacy `.font-medium` also sets `letter-spacing: …` |
| Tailwind's rule would newly style legacy elements | `whitespace-normal` | … also styles legacy elements: `.whitespace-normal` (gets `white-space: normal`) |
| two classes set the same properties | `flex hidden`, `p-2 p-4` | `hidden` conflicts with `flex`: both set `display` |
| undefined CSS variable | `p-(--spcae-100)` | undefined CSS variable; did you mean `--space-100`? |
| variable value doesn't fit the property Tailwind picks | `bg-(--space-200)` | sets `background-color` but `--space-200` is `0.5rem` … |
| hex literal that a token already holds | `bg-[#caedd5]` | `#caedd5` is the value of `--success-200`; write `bg-(--success-200)` |

## Where the knowledge comes from

Nothing is a hand-written table. `generator/tw-manifest.mjs` loads the pinned Tailwind's design system
(`__unstable__loadDesignSystem`) with your Tailwind input CSS and asks it:

- every class in `getClassList()`, and the CSS properties it sets (`candidatesToCss`);
- for each functional root (`p`, `bg`, `border-t`, …), which value shapes it accepts. `getClassList()`
  leaves out valid classes like `p-13`, `w-7/9`, `opacity-37`, `bg-red-500/37` and every arbitrary
  value, so the generator probes one sample per shape. Arbitrary values are matched by the set of CSS
  data types they satisfy, using a port of Tailwind's `inferDataType` predicates (`datatype.rs`);
- variants, and which children compound variants (`group-*`, `not-*`) accept;
- custom properties from `@theme` and the legacy CSS, with their values;
- legacy classes Tailwind also generates, checked two ways:
  - **usage:** legacy `.X { }` adds or changes declarations on your Tailwind element. Values are
    compared after resolving `var()` and `calc()`, so `calc(2 * var(--space-100))` equals
    `calc(var(--spacing) * 2)`. Extra custom properties that no legacy rule reads are ignored.
  - **emission:** legacy elements carrying `X` (any selector that puts `.X` on an element, compound
    ones included, `:not(.X)` excluded) get Tailwind's declarations too. This is harmless where that
    legacy rule already sets the property. It is a `tw!` error only when nothing emits the class
    yet, so the `tw!` use would be the first. If Tailwind's own scanner (`@tailwindcss/oxide`,
    same `@source` config, contents of `tw!` literals ignored) already finds the class in the
    sources, the rule is emitted anyway. That case goes into the manifest's `emission` section,
    printed by `--report`.

  Because of the emission check, the manifest depends on whether the sources spell those few
  classes outside `tw!`. Adding or removing the last such spelling makes it stale.

All of it goes into a checked-in `tw-manifest.json`. `tests/exact.rs` compares the macro's answers
against real Tailwind for 19,071 utilities (the class strings of a real app, anonymized, plus every root × value
shape) and 2,324 variant forms. Current result: no disagreements.

## Setup

1. Install the tool: `cargo install --git https://github.com/akesson/tailwind-typed cargo-tw`,
   or the prebuilt binary of a tagged release (Linux and macOS):
   `cargo binstall --git https://github.com/akesson/tailwind-typed cargo-tw`.
   It embeds the Node generator and installs its pinned `tailwindcss` and `@tailwindcss/oxide` into
   `~/.cache/tailwind-typed/` on first use, so Node.js and npm must be available. The pinned version
   must match the Tailwind your build uses (`generator/package.json`).
2. Add `tailwind-typed.json` next to where the manifest should live (the workspace root):

   ```json
   {
     "tailwind_version": "4.1.5",
     "input": "crates/apps/my-app/tailwind.css",
     "legacy": ["crates/assets/style/gen/index.css"],
     "extra_vars": ["--progress-*"],
     "allow_collisions": [],
     "bans": {
       "variants": { "hover": "use [&:hover]: for parity with the legacy hover rules" },
       "utilities": { "font-bold": "the design system has no bold" }
     }
   }
   ```

   - `legacy`: compiled CSS that is loaded alongside Tailwind. Optional.
   - `extra_vars`: variables set outside CSS (inline styles). A trailing `*` matches a prefix.
   - `allow_collisions`: legacy collisions you have checked and accept, either as a list of classes
     (both checks) or per check: `{"overflow-hidden": "emission"}` (`"usage"`, `"emission"`, `"all"`).
   - `bans`: a banned variant also matches inside compound variants (`hover` bans `group-hover`).
3. Generate: `cargo tw manifest` writes `tw-manifest.json`. In CI, run `cargo tw manifest --check`:
   it fails if the manifest is stale. `--report` also lists legacy elements that Tailwind already
   styles. The legacy CSS must exist first, so if it's a build output, run the check after the build.
4. Depend on `tailwind-typed` (with `features = ["dioxus"]` for `class: tw!(…)` in rsx). The macro uses the nearest `tw-manifest.json` in the compiling crate's
   directory or its parents, or `$TAILWIND_TYPED_MANIFEST` (relative to the crate). Cargo rebuilds
   the crates that use `tw!` when the manifest changes.

## `cargo tw`

| Command | What it does |
|---|---|
| `cargo tw manifest [--check] [--report]` | generate / verify `tw-manifest.json` |
| `cargo tw fmt [--check]` | sort the classes in `tw!`, `tw_fmt!` and `#[tw]` literals into Tailwind's order |
| `cargo tw inline [--check]` | write `@source inline("…")` with every class written in those literals |
| `cargo tw dead` | list legacy CSS classes no source file spells out |

All read `tailwind-typed.json` (the nearest one, or `--config`) and scan the `.rs` files under its
directory, honoring `.gitignore`. The literals are found by lexing, so uses inside `rsx!` count.

- **fmt** uses Tailwind's own order (`getClassOrder`), the order prettier-plugin-tailwindcss produces:
  `"p-2 flex hover:p-4 mt-1"` → `"mt-1 flex p-2 hover:p-4"`. In `tw_fmt!` each run of classes
  between placeholders is sorted, the placeholders stay where they are, and the literal's whitespace
  and line breaks are kept. Literals with escape sequences (`\t`) are left as written.
- **inline** writes the file named by `"inline"` in the config. Including it in the Tailwind input
  together with `@source not` for the `.rs` files makes Tailwind generate exactly the checked
  classes, and nothing for words in legacy class strings (no new emission hazards). The trade-off:
  the file must be regenerated whenever a literal changes (`cargo tw inline --check` in CI), and
  classes passed through `unchecked(…)` are no longer generated.
- **dead** is a candidate list, not a deletion list. Classes inside `tw!` literals don't count as
  uses (those are Tailwind's), and classes assembled at runtime (`format!`, derive macros that
  build class names from a prefix) are reported although they're used.

Node is needed for `manifest`, `fmt` and `dead`: they ask Tailwind's design system or parse the
legacy CSS with PostCSS. `inline` is pure Rust.

## Compile time

Proc macros and their dependencies build without optimization by default. Checking is fast enough
either way, but with optimization reading the manifest drops from ~50 ms to ~4 ms per crate:

```toml
[profile.dev.build-override]
opt-level = 3
```

## Limits

- Error spans cover the whole string literal, because stable Rust can't point inside one. The
  message repeats the literal and underlines the offending class.
- Conflicts across `tw_fmt!` parts are checked only for `const` and `TwVariant` placeholders (see
  above), and the `TwVariant` check only runs in a full build.
- The manifest isn't embedded anywhere. An unused function's `include_bytes!` only makes cargo
  rebuild when it changes. Measured: 200 `tw!` calls add 34 KB to a debug rlib and nothing to the
  native or wasm binary.
- Conflicts are detected when two classes in the *same literal and variant context* set exactly
  the same properties. This is the rule Tailwind IntelliSense uses. `p-2 px-4` is not a conflict.
- Legacy collisions cover classes that legacy selectors put on elements. Cascade effects from element
  or descendant selectors (`* { letter-spacing: normal }`) are out of reach.
- A rare arbitrary value whose type signature matches no probe sample is accepted, with its
  properties unknown. It then never takes part in conflict detection.
