# tailwind-typed

Tailwind v4 classes checked at compile time, against *your* Tailwind setup.

```rust
use tailwind_typed::tw;

const BADGE: &str = tw!("inline-flex items-center gap-(--space-100) px-(--space-200)");
```

`tw!` expands to the same `&'static str`, with whitespace collapsed. For rsx class strings with
interpolated parts there is `tw_fmt!`, which expands to `format!(...)` (a `String`):

```rust
rsx! { span { class: tw_fmt!("{BADGE} px-(--space-200) {surface} {class}"), {text} } }
```

As in rsx, a placeholder may be any expression (`{item.class()}`, `{Size::Md.classname()}`). It's
passed to `format!` as a named argument, so positional `{}` arguments still line up. A type error
inside such an expression is reported at the macro call, not at the expression. An expression that
contains string literals ends an ordinary `"…"` literal, so either use a raw string
(`tw_fmt!(r#"{if full { "w-full" } else { "" }} {base}"#)`) or, usually clearer, a positional
argument (`tw_fmt!("{} {base}", if full { "w-full" } else { "" })`).

The literal classes are checked. Each `{...}` must stand for whole classes separated by spaces, so
`p-{n}` (a class assembled at runtime) is an error. What the placeholders contain isn't checked yet;
that's the planned `Tw` type. Note that rsx merges several `class:` attributes only when all of them
are plain format literals, so put conditional parts into the one `tw_fmt!`:
`tw_fmt!("{BASE} {}", if full { "w-full" } else { "" })`.

Both fail to compile when a class:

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

1. Install the generator once: `cd generator && npm install`. It pins `tailwindcss` and
   `@tailwindcss/oxide` to the version your build uses; change `generator/package.json` if yours differs.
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
3. Generate: `node path/to/tailwind-typed/generator/tw-manifest.mjs tailwind-typed.json`
   writes `tw-manifest.json`. In CI, run the same command with `--check`: it fails if the
   manifest is stale. `--report` also lists legacy elements that Tailwind already styles. The
   legacy CSS must exist first, so if it's a build output, run the check after the build.
4. Depend on `tailwind-typed`. The macro uses the nearest `tw-manifest.json` in the compiling crate's
   directory or its parents, or `$TAILWIND_TYPED_MANIFEST` (relative to the crate). Cargo rebuilds
   the crates that use `tw!` when the manifest changes.

## Limits

- Error spans cover the whole string literal, because stable Rust can't point inside one. The
  message repeats the literal and underlines the offending class.
- Only literal text is checked. Values interpolated into `tw_fmt!`, and runtime-built strings, are
  not. The planned `Tw` type will require placeholders to be checked class lists, which will also let
  conflicts across fragments be detected.
- The manifest isn't embedded anywhere. An unused function's `include_bytes!` only makes cargo
  rebuild when it changes. Measured: 200 `tw!` calls add 34 KB to a debug rlib and nothing to the
  native or wasm binary.
- Conflicts are detected when two classes in the *same literal and variant context* set exactly
  the same properties. This is the rule Tailwind IntelliSense uses. `p-2 px-4` is not a conflict.
- Legacy collisions cover classes that legacy selectors put on elements. Cascade effects from element
  or descendant selectors (`* { letter-spacing: normal }`) are out of reach.
- A rare arbitrary value whose type signature matches no probe sample is accepted, with its
  properties unknown. It then never takes part in conflict detection.
