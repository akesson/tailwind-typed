# tailwind-typed

Tailwind v4 classes checked at compile time, against *your* Tailwind setup.

```rust
use tailwind_typed::{tw, tw_fmt, unchecked, Tw, TwString, TwVariant};

const BADGE: Tw = tw!("inline-flex items-center gap-(--space-100) px-(--space-200)");
const BADGE_LG: Tw = tw!("{BADGE} text-lg");                      // consts compose

#[derive(TwVariant, Clone, Copy, PartialEq)]
enum Size {
    #[tw("size-4")] Small,
    #[tw("size-6")] Large,
}

fn badge(full: bool) -> TwString {
    tw_fmt!("{BADGE} {}", if full { "w-full" } else { "w-auto" }) // branches are checked too
}

rsx! {
    span { class: BADGE, {text} }                                  // `dioxus` feature
    span { class: tw_fmt!("{} bg-(--surface-raised) {size}", badge(full)), {text} }
}
```

- `tw!("…")` checks the literal and expands to a `Tw` constant (whitespace collapsed; `.as_str()`,
  `Display`). Only the macros create a `Tw`, so holding one means the classes passed the check.
  `{CONST}` placeholders name other `Tw` (or `TwVariant`) consts and are joined at compile time:
  `tw!("{BASE} p-4")` is a `const` and conflicts with `BASE` are errors.
- `#[derive(TwVariant)]` checks one literal per variant of a unit-only enum (`{CONST}` works there
  too). `size.tw()` returns the variant's `Tw` (a `const fn`; the `TwClasses::tw` trait method gives the
  same classes as a `TwString`; with `TwClasses` in scope, a `&&Size` receiver picks the trait
  method). It replaces hand-written
  `match self { Small => "size-4", … }` methods.
- `tw_fmt!("…")` checks its literal classes and expands to a `TwString`: an owned class list that
  derefs to `&str`, converts `.into()` a `String`, and is itself a placeholder, so helpers can return
  one and callers compose it. The result is normalized like `tw!`: single spaces, no leading or
  trailing whitespace, and a `None` or `""` part adds nothing. Every `{…}` must stand for whole classes separated by spaces (`p-{n}` is
  an error) and be a checked class list:

  | Placeholder value | Example |
  |---|---|
  | a `Tw` or `TwString` | `{BASE}`, `{item.bg_class()}` returning `Tw`, `{badge(full)}` |
  | a `TwVariant` enum | `{size}`, `{Size::Small}` |
  | your type implementing `TwClasses` | `{button}` (see below) |
  | a string literal, checked as a class list | `{}` with `"w-full"` |
  | an `if`/`match` whose branches are those | `{}` with `if full { "w-full" } else { "w-auto" }` |
  | an `Option` of those, `None` adds nothing | `{}` with `full.then_some("w-full")`, `if full { "w-full" }` |
  | a string from elsewhere, explicitly | `{}` with `unchecked(&props.class)` |

  A plain `&str` or `String` value is a compile error (`` `String` is not a checked class list ``).
  Placeholders may be any expression (`{item.bg_class()}`), `{}`/`{0}` take arguments as in `format!`.
  String literals count as class lists where the expression can evaluate to them: an `if`/`match`
  branch, a block's last expression, `Some(…)`, `.then_some(…)`, `.then(|| …)`. An `if` without `else`
  makes the whole expression an `Option` (`None` when no branch applies), so it can sit in an
  `else if` chain or a `match` arm next to plain branches. Inside the format string itself such an expression needs a
  raw string (`tw_fmt!(r#"{if full { "w-full" } else { "" }}"#)`); an argument reads better.

**Conflicts across parts.** `tw_fmt!` also checks the literal against the parts, and parts against
each other:

```rust
const BASE: Tw = tw!("flex p-4");
tw_fmt!("{BASE} p-2")
// error: `p-2` conflicts with a class in `{BASE}`: both set `padding`; which one wins depends on stylesheet order

tw_fmt!("w-4 {}", if full { "w-full" } else { "" })
// error (at "w-full"): `w-full` conflicts with `w-4` in the tw_fmt! string: both set `width`; …

#[derive(TwVariant)] enum Size { #[tw("px-2")] Small, #[tw("px-4 h-8")] Large }
tw_fmt!("px-3 {size}")
// error: `px-3` conflicts with a class `{size}` can hold: both set `padding-inline`; …
```

The same class in two parts is not a conflict, so helpers that share a class compose:
`tw_fmt!("{button()} {card()}")` is fine when both contain `flex` (it then appears twice in the
result, which is harmless). Only different classes that set the same properties conflict.

- String-literal branches are checked by the macro: errors point at the branch, already in
  `cargo check` and rust-analyzer.
- A `const` (a path ending in an `UPPER_CASE` name, like `{BASE}`, `{styles::CARD}`, or `W_FULL` in a
  branch) is checked by value, also in `cargo check`. Such a const must be a `Tw` or a `TwVariant`
  value (an `Option<Tw>` const, or a const of your own `TwClasses` type, is a compile error; bind it
  to a lowercase name first:
  `let maybe = MAYBE;`). A const reached through a type (`{Self::CARD}`, `{T::CLS}`, `{Item::CLS}`,
  `{Button::BASE}`) may involve a generic parameter, so its value check runs in a full build only,
  and it is checked against a `TwVariant` placeholder at runtime, not at compile time.
- A `TwVariant` placeholder is checked against every variant its type can hold. The macro doesn't know
  the type, only the compiler does, so this check runs when the code is built (`cargo build`,
  `dx serve`), not in `cargo check`.
- Everything else (`{item.bg_class()}`, a `let`, a `TwString`) is only known at runtime. In debug
  builds `tw_fmt!` checks it then and panics on a conflict:
  `` tw_fmt!: `w-4` conflicts with a class in `{width(true)}` (`w-full`): both set `width`; … ``.
  A `TwString` keeps its parts' conflict keys, so composing it is checked the same way. Release
  builds skip this. `unchecked(…)` takes no part in any check, and an argument used twice
  (`{0} … {0}`) is not a conflict with itself.

**Classes from a struct's data.** Implement `TwClasses` for your type; its one method returns a
`TwString`, which only the macros (and `unchecked(…)`) create, so the classes are checked like any
other:

```rust
struct Button { size: Size, full: bool }

impl TwClasses for Button {
    fn tw(&self) -> TwString {
        tw_fmt!("{BASE} {self.size} {}", self.full.then_some("w-full"))
    }
}

tw_fmt!("{button} mt-2")                 // a placeholder, also `Option<Button>`, `&Button`
rsx! { button { class: button.tw() } }
fn wrap(inner: &impl TwClasses) -> TwString { tw_fmt!("{inner} mt-2") }
```

The classes inside `tw()` are checked at compile time as usual. Its conflicts with the surrounding
`tw_fmt!` depend on the data, so they are a runtime check (debug builds), as for any `TwString`.

- Don't use `{self}` inside your own `tw()`: it calls `tw()` again, forever (a stack overflow).
- A const of your type is a placeholder only through a lowercase binding
  (`let primary = PRIMARY;`, then `{primary}`).
- Use it generically (`&impl TwClasses`); `dyn TwClasses` is not possible. For a list of mixed
  types, collect their `TwString`s.

rsx merges several `class:` attributes only when all of them are plain format literals, so put
conditional parts into the one `tw_fmt!`: `tw_fmt!("{BASE} {}", if full { "w-full" })`.

`group` and `peer` (and `group/item`, `peer/email`) are accepted: they are the markers the
`group-*:`/`peer-*:` variants select on, and set nothing themselves.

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
| arbitrary value that a class of the same root sets | `h-[1rem]`, `tracking-[0.0125rem]` | `h-[1rem]` is `h-4`; write that |
| …or differs from a token's only by rounding | `tracking-[0.013rem]` | differs from `tracking-1` (`0.0125rem`) only by rounding; write `tracking-1` |

**An arbitrary value the theme has a name for.** `root-[value]` is an error when a class of the same
root sets the same properties to that value: a theme token (`--tracking-1: 0.0125rem` gives
`tracking-1`), a multiple of the spacing (`w-[3.3125rem]` is `w-13.25`), a named one (`leading-[1.5]`
is `leading-normal`). The suggested class keeps the modifier (`text-[0.8888rem]/6` is `text-5/6`)
and passes every other check, so a class that collides with a legacy one, or is banned, is not
suggested. It is also an error when the value differs from a token or a named value (not a multiple of
the spacing) only by rounding: by at most half a unit of the last decimal of the less precise one,
which has three decimals or more (`0.013rem` and `0.0125rem`, `0.88875rem` and `0.8888rem`; `1rem`
and `1.1rem` are two values). What is not one of these:

- another unit: `tracking-[0.2px]` is not `tracking-1`. A rem is the root's font size, 16px only
  by default, so the two are different CSS.
- a class that sets more: `text-[0.875rem]` is not `text-sm` when `text-sm` sets a `line-height` too.
- a token that has another value somewhere (under `.dark`, in a media query, in a later rule), is set
  outside CSS (`extra_vars`) or on some elements only: its class doesn't set one value.
- a token of another root: `w-[1rem]` is `w-4`, never `w-(--space-400)` because that is `1rem` too.
- a value with `var()`, `calc()`, a type hint (`text-[length:…]`) or `%`, an arbitrary property
  (`[letter-spacing:…]`), a negative utility (`-mt-[1rem]`).

The manifest of a `cargo-tw` before 0.2.5 doesn't say what named classes set: with it, this is not
checked.

## Token values in Rust

`tw_px!` and `tw_rem!` are a custom property's length as a number, for the maths that Rust does with
a token: a position measured in the DOM, a size written into a style.

```rust
use tailwind_typed::{tw_px, tw_rem};

// --space-200: 0.5rem;  --space-400: 1rem;  --spacing-4: var(--space-400);
const TOOLTIP_GAP_PX: f64 = tw_px!("--space-200");            // 8.0
const CELL_PADDING_REM: f32 = tw_rem!("--spacing-4");         // 1.0: var() is followed
const COLUMN_GAP: usize = tw_px!("--space-400") as usize;     // 16
const INNER_REM: f32 = 18.75 - 2.0 * tw_rem!("--space-400");  // 16.75
```

- The value is the manifest's, read at compile time: a custom property of `@theme` or of the legacy
  CSS. When a token of the Tailwind stylesheet changes, the build fails until `cargo tw manifest`
  has run, as for `tw!`. A token of a **legacy stylesheet** is not followed by the build (see
  "Where the knowledge comes from"): after a change to one, the number is the old one until
  `cargo tw manifest` runs, and only `cargo tw check` says so. Run it in CI.
- The property's value is a length in px or rem, or `0`, or a `var(--other)` that leads to one. A
  fallback (`var(--other, 1rem)`) is not used: the variable may be set where the manifest doesn't
  see it. `tw_px!` of a rem value and `tw_rem!` of a px value convert with 1rem = 16px, the
  browsers' default: a page that sets another font size on its root element has other px.
- The value is the one that every element has. A property that has another value somewhere (under
  `.dark`, in a media query, in a later rule) has no number: the manifest lists these, so one of
  an earlier `cargo-tw` must be regenerated.
- The number is a float literal without a suffix, so it is an `f32` or an `f64` as its place asks,
  and an `f64` where nothing does. (`tw_px!("--x").round()` with no type in sight is rustc's
  "ambiguous numeric type": give it one.)
- A name with a character that CSS escapes is written as the theme has it (`"--spacing-0.5"`) or as
  CSS does (`"--spacing-0\\.5"`).

They fail to compile when the property:

| Problem | Example | Error |
|---|---|---|
| is not defined | `--spcae-400` | undefined CSS variable; did you mean `--space-400`? |
| is no length in px or rem | `--text-default`, `calc(…)`, `50%`, `2em`, `16` | `--text-default` (`var(--grey-1200)`) is `#1d1e1b`, not a length in px or rem |
| has another value somewhere | `:root { --gutter: 1rem }` and `@media (…) { :root { --gutter: 2rem } }` | `--gutter` is `1rem`, but has another value somewhere …, so it has no one value |
| is defined on some elements only | `.card { --size: 1rem }` | `--size` is defined on some elements only, so it has no one value |
| is set outside CSS (`extra_vars`), also when the CSS starts it with a value | `--progress-split` | … so its value is not known at build time |
| leads to one of these through `var()` | `--pad: var(--user-pad, 1rem)` | `--pad` is `var(--user-pad, 1rem)` (its fallback is not used …): undefined CSS variable `--user-pad` … |
| differs between the projects of a crate | | `--space-100` is not the same in every project of this crate: … |

## Where the knowledge comes from

Nothing is a hand-written table. `crates/cargo-tw/generator/tw-manifest.mjs` loads the Tailwind design system
(`__unstable__loadDesignSystem`) of the version you pin, with your Tailwind input CSS (its `@import`s,
`@plugin`s and `@config`, resolved from your project like a bundler would), and asks it:

- every class in `getClassList()` and every static utility (deprecated ones like `break-words` are
  left out of the list), and the CSS properties each sets (`candidatesToCss`);
- for each functional root (`p`, `bg`, `border-t`, …), which value shapes it accepts. `getClassList()`
  leaves out valid classes like `p-13`, `w-7/9`, `opacity-37`, `bg-red-500/37` and every arbitrary
  value, so the generator probes one sample per shape. Arbitrary values are matched by the set of CSS
  data types they satisfy, using a port of Tailwind's `inferDataType` predicates (`datatype.rs`);
- variants, which children compound variants (`group-*`, `not-*`) accept, also below one another
  (`group-not-active` is something, `group-not-hover` is nothing), and how strictly a
  version validates values (4.3 requires `data-[…]`/`aria-[…]` to form an attribute selector);
- custom properties from `@theme` and the legacy CSS, with their values, and which of them have
  another value somewhere (under a selector, in a media query, in a later rule);
- for each functional root whose arbitrary value goes into its declarations as written
  (`tracking-[1.2345rem]`), the value each of its named classes sets, with `var()` and `calc()`
  resolved (`tracking-1` is `0.0125rem`), and what a bare number of it is a multiple of (`h-13` is 13
  × `0.25rem`);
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
    printed by `--report`. Only `@source` and `source(…)` directories are scanned for this: what
    Tailwind finds by automatic detection depends on the directory it is run in, so a project
    without `@source` gets the error although a plain string spells the class.

  Because of the emission check, the manifest depends on whether the sources spell those few
  classes outside `tw!`. Adding or removing the last such spelling makes it stale.

All of it goes into a checked-in `tw-manifest.json`, one entry per line so it diffs and merges. It
also records a hash of every project file it was derived from (the input CSS and what it imports,
plugins) and the config fields it was generated from (not `lint` or `inline`). When one of them changes, the macro fails with
`` tw-manifest.json is stale: app/tailwind.css changed since it was generated; regenerate it with `cargo tw manifest` ``
instead of answering from outdated facts, and cargo rebuilds the crates that use the macros when
those files change. In a build the error is reported once per crate, at its first macro call; the
other calls are still checked against the stale manifest, so their errors may be outdated until you
regenerate. rust-analyzer shows it at every call.

The macros don't look at the legacy stylesheets: only `cargo tw` says whether the manifest is the
one for them (`cargo tw check`, and every command that reads the manifest). A legacy stylesheet is
often what a build script writes, and a crate that doesn't depend on the script's crate may be
compiled before the script has run. The stylesheet it would find is then the one of an earlier
build (of another branch, or from a CI cache), which a macro can't tell from one that was edited
after the manifest was generated. So an edit to a legacy stylesheet neither fails a build nor
rebuilds a crate: run `cargo tw check` before a commit and in CI, after the build that writes the
stylesheet. (A legacy stylesheet that Tailwind's input imports as well is an input like the others:
its bytes change what Tailwind generates.)

When the build that writes the legacy stylesheet needs a `tw!` crate compiled (the crate is a
build dependency of the script's crate, say), a collision can keep itself alive: you delete the
legacy rule a class collides with, the manifest still has the collision, so the crate doesn't
compile, so the stylesheet without the rule is never written. `TAILWIND_TYPED_SKIP_COLLISIONS=1`
is the way out. With it the macros don't report legacy collisions (everything else is checked):

```sh
TAILWIND_TYPED_SKIP_COLLISIONS=1 cargo check -p styles   # writes the stylesheet
cargo tw manifest                                        # the collision is gone
```

It is for that one build, not a setting: `cargo tw check` doesn't look for collisions in `tw!`
literals, so with the variable always set nothing reports them. Cargo rebuilds the `tw!` crates
when it is set or unset, so the next build without it reports the collisions that are left.

For `cargo tw`, a legacy stylesheet is hashed by what the manifest takes from it, not by its
bytes, so most edits to it leave the manifest fresh:

```css
.card__title { padding: 8px }      /* was 4px: not stale, Tailwind has no `card__title` */
.flex { display: inline-flex }     /* was flex: stale, Tailwind has `flex` too */
/*# sourceMappingURL=… */          /* a comment after the rules: not stale */
```

What counts: the rules of the classes Tailwind has too, every custom property declaration, which
custom properties are read with `var()`, and the names of the classes Tailwind could have (a new
`.text-muted` makes the manifest stale, since `text-` starts Tailwind classes; with
`allow_legacy_classes`, any new class does). A comment or a run of whitespace reads as one space,
and as none around a rule, so a dev build of the stylesheet with a source map and a release build
without one are the same. A minified build is not: `display:flex` is not `display: flex`. A
stylesheet the generator can't read this way is hashed by its bytes, so that every edit to it makes
the manifest stale: one with an unquoted `url(…)` that has a quote or a parenthesis in it, or with
rules nested deeper than 64. A class Tailwind has too that is written with an escape (`.fl\65x`)
does that to every legacy stylesheet.

`tests/exact.rs` compares the macro's answers against real Tailwind for 21,408 utilities (the class
strings of a real app, anonymized, plus every root × value shape, including roots new in 4.3) and
2,381 variant forms, for Tailwind 4.1.5, 4.1.18, 4.2.4 and 4.3.5. Current result: no
disagreements.

## Setup

1. Install the tool, in the same version as the `tailwind-typed` dependency (they are released
   together; `cargo tw check` fails when the tool is the newer of the two or from another release
   line, and warns when it is the older):

   ```sh
   cargo binstall cargo-tw@0.2.5          # prebuilt binary (Linux, macOS, Windows)
   cargo install cargo-tw@0.2.5 --locked  # or built from source
   ```

   Straight from the repository: `cargo install --git https://github.com/akesson/tailwind-typed --tag v0.2.5 cargo-tw`
   (`cargo binstall --git … cargo-tw` for the binary).

   It embeds the Node generator and installs `tailwindcss` and `@tailwindcss/oxide` of the version in
   `"tailwind_version"` into the user cache on first use, so Node.js and npm must be available. The
   cache is `$XDG_CACHE_HOME/tailwind-typed/` (`~/.cache/tailwind-typed/` by default,
   `%LOCALAPPDATA%` on Windows). In CI, keep that directory in the job cache, or run
   `cargo tw install` when building the image (it needs only `tailwind-typed.json`), so jobs don't
   download Tailwind each time. Set `"tailwind_version"` to the Tailwind your build uses:
   `cargo tw init` writes the version of the `tailwindcss` in your `node_modules` if there is one,
   else 4.1.5. That one installs from a lockfile, other versions (tested: 4.1.18, 4.2.4, 4.3.5) from npm.
   Tailwind's design-system API is unstable, so a minor version outside 4.1 to 4.3 prints a warning,
   and a version without that API is an error; this repository's CI compares the checker with the
   newest Tailwind release every week.
2. Keep Tailwind from reading the two files this tool adds. Tailwind scans every file under its
   sources for class names, and the manifest lists every Tailwind class: a build that reads it
   emits them all (4.4 MB of CSS instead of 4.5 KB in a small project). In the stylesheet that
   imports Tailwind:

   ```css
   @import "tailwindcss";
   @source not "./tw-manifest.json";
   @source not "./tailwind-typed.json";
   ```

   `cargo tw init`, `manifest` and `check` fail when Tailwind's sources cover a manifest or a
   config (another project's too), and print the lines for your layout. Where the import has no
   `source(…)`, Tailwind also scans the directory it is run in, which the tool can't know: it
   assumes the config's or the stylesheet's directory, so a line it asks for can be broader than
   your build needs (it is harmless then).
3. In the workspace root, `cargo tw init` finds the stylesheet that imports Tailwind, writes
   `tailwind-typed.json` and generates the manifest. A full config (paths are relative to the
   config's directory):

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

   - `input`: the stylesheet with `@import "tailwindcss"`.
   - `legacy`: compiled CSS that is loaded alongside Tailwind. Optional, but when a page loads
     other CSS it is what makes `tw!` report the classes that CSS changes (see the checks above).
   - `allow_legacy_classes`: `true` lets `tw!` literals use legacy classes Tailwind doesn't know
     (`tw!("card p-4")`), so they're typo-checked too. They set nothing as far as conflicts go.
   - `manifest`: where to write the manifest (default `tw-manifest.json` next to the config).
   - `inline`: the file `cargo tw inline` writes.
   - `lint`: `true` makes `cargo tw check` also run `cargo tw lint`. Turn it on when the last
     plain `class:` string is gone: until then `lint` fails, and is a to-do list.
   - `extra_vars`: variables set outside CSS (inline styles). A trailing `*` matches a prefix.
   - `allow_collisions`: legacy collisions you have checked and accept, either as a list of classes
     (both checks) or per check: `{"overflow-hidden": "emission"}` (`"usage"`, `"emission"`, `"all"`).
   - `bans`: a banned variant also matches inside compound variants (`hover` bans `group-hover`).
4. Regenerate with `cargo tw manifest` after changing the config or the CSS (the macro tells you),
   and after updating `tailwind-typed`: a manifest of an earlier release is still read, but it says
   only what that release asked Tailwind.
   Commit `tw-manifest.json` (one entry per line, so it diffs and merges), so a build needs neither
   Node nor `cargo-tw`; or keep it out of git and run `cargo tw manifest` before every build.
   In CI, run `cargo tw check`: it fails if the manifest is stale (and says which entries
   changed), a literal is unsorted, the inline file is outdated, or `cargo-tw` is newer than
   the `tailwind-typed` in `Cargo.lock` or from another release line (an older one only warns). `cargo tw manifest --report` lists legacy elements that Tailwind already
   styles. The legacy CSS must exist first and be the current one, so if it's a build output, run
   the check after the build.
5. Depend on `tailwind-typed`: `cargo add tailwind-typed@0.2` (with `--features dioxus` for
   `class: tw!(…)` in rsx). The macro checks a crate against the manifest of its project: the
   nearest `tailwind-typed.json` (or `tw-manifest.json`) in the crate's directory or its parents
   decides which (a link can name several, see below), unless `$TAILWIND_TYPED_MANIFEST` names a
   manifest (relative to the crate). Cargo rebuilds the crates that use `tw!` when the manifest
   changes.

## Several apps in one workspace

One manifest describes one Tailwind input. When a workspace has several apps, each with its own
stylesheet, and crates they share, a class in a shared crate must exist in every app. Give the
workspace root a config whose `input` holds only what all apps share, and each app directory a
config and manifest of its own:

```
tailwind-typed.json   tw-manifest.json   shared.css      what every app has
crates/ui/                                               checked against the root manifest
crates/apps/shop/     tailwind-typed.json  tw-manifest.json  tailwind.css  (@import "../../../shared.css")
crates/apps/admin/    tailwind-typed.json  tw-manifest.json  tailwind.css
```

The nearest `tailwind-typed.json` decides, so `crates/ui` can only use what `shared.css` defines,
and a class that exists only in the shop's theme is an error there and in `admin`, but fine in
`shop`. Without a stylesheet that the apps share, the root's `input` can be the stylesheet of the
app with the smallest theme. `cargo tw` treats a directory with its own `tailwind-typed.json` as a
separate project: run it in the root for the shared crates and in each app directory for that app,
or with `--all` once for every project in the Cargo workspace (`cargo tw check --all`).

Apps whose Tailwind scans a directory above them (`@source "../.."`) read each other's manifests
and configs: exclude them all with one pattern per file name, in the shared stylesheet or in each
app's (`@source not "../../**/tw-manifest.json";`, and the same for `tailwind-typed.json`).

A crate that is compiled into one app only, but lives outside the app's directory, belongs to that
app's project. Say so with a `tailwind-typed.json` that holds nothing but a link, in the crate or in
a directory of such crates:

```
crates/pages/tailwind-typed.json     { "project": "../apps/shop" }
crates/pages/cart/                   checked against the shop's manifest
crates/pages/checkout/
```

`crates/pages/cart` can now use the shop's theme, and `cargo tw` run for the shop (in its directory,
or anywhere under `crates/pages`) covers these crates too: links are looked for in the whole Cargo
workspace. Cargo rebuilds a crate when its link changes, but can't see a new one: after adding a
link, `cargo clean -p <crate>` or edit a source file.

A crate that several apps compile, but not all, is checked against each of them: the link takes a
list.

```
crates/pages/login/tailwind-typed.json   { "project": ["../../apps/shop", "../../apps/admin"] }
```

`login` can use what both themes have. A class that one of them lacks is an error that names it:

```
error: unknown utility `animate-marquee`: Tailwind 4.1.5 generates nothing for it (in the project of ../../apps/admin/tailwind-typed.json)
```

`cargo tw` run inside such a crate runs for each of its projects. What can differ between projects
is taken from the first in the list: the order `cargo tw fmt` sorts the crate's classes in (a theme's
breakpoints change it), and the conflict keys (which classes set the same properties; they differ
between projects that pin different Tailwind versions or redefine a utility).

`cargo tw check` fails when an app compiles a crate that isn't checked against the app's project
(through path dependencies, optional ones included), and prints the link that fixes it:

```
error: `login` is checked against crates/apps/shop/tailwind-typed.json only, but `admin` (CSS from crates/apps/admin/tailwind.css) compiles it too, and that CSS may lack a class the crate uses. Check the crate against each: put {"project":["../../apps/shop","../../apps/admin"]} in crates/pages/login/tailwind-typed.json
```

A crate of a project whose directory is above the app's (the shared root) is fine: its classes are
what every app has. A binary without CSS of its own (a server that renders the shop's pages) belongs
to the app whose CSS it ships: link its directory to that project, as for a crate.

## `cargo tw`

| Command | What it does |
|---|---|
| `cargo tw init [--input <css>]` | write `tailwind-typed.json` and generate the manifest |
| `cargo tw manifest [--check] [--report]` | generate / verify `tw-manifest.json` |
| `cargo tw fmt [--check]` | sort the classes in `tw!`, `tw_fmt!` and `#[tw]` literals into Tailwind's order |
| `cargo tw inline [--check]` | write `@source inline("…")` with every class written in those literals |
| `cargo tw lint` | list rsx `class:` strings nothing checks (also in `if`/`match` branches), and `unchecked(…)` uses; fails on the former |
| `cargo tw migrate [--check]` | wrap the `class:` strings that pass the check in `tw!` |
| `cargo tw verify [--fix]` | check the class lists in every `tw!`, `tw_fmt!` and `#[tw]` literal as the macros do, without compiling, and list every error in them; `--fix` writes the class an arbitrary value is named by |
| `cargo tw dead` | list legacy CSS classes no source file spells out |
| `cargo tw check` | `manifest --check`, `fmt --check`, `inline --check` (if configured), `verify`, `lint` (if enabled), that `cargo-tw` matches the `tailwind-typed` in `Cargo.lock`, and that no app compiles a crate checked against other projects only |
| `cargo tw install` | install the generator for the configured Tailwind into the user cache (for CI images) |

Every command but `init` takes `--all`: it runs for every project in the Cargo workspace, each
under its config's path (`cargo tw fmt --all`, `cargo tw manifest --all`). What there is to report
in a crate of several projects (literals to sort, class strings that are unchecked or can be wrapped,
a missing dependency, an app of another project that compiles it) is then listed once, under the
first project of its link, and the crate's other projects say where:

```
crates/apps/admin/tailwind-typed.json:
crates/pages/login is covered under crates/apps/shop/tailwind-typed.json
all class literals are in Tailwind order
```

The same holds for a command run inside such a crate. Run for one project alone, it reports all of
that project's crates.

`cargo tw --help` and `--version` work anywhere. An unknown flag, a flag the command doesn't take
or a stray argument is an error (exit code 2) and nothing is written, so a typo like `--chekc`
can't turn a check into a rewrite.

The commands read `tailwind-typed.json` (the nearest one, or `--config`) and scan the `.rs` files under its
directory and under the directories linked to it (see above), honoring `.gitignore`. Messages name
files as seen from the directory the command is run in. The literals are found by lexing, so uses inside `rsx!` count, and
string literals in `tw_fmt!` argument branches count as class literals.

- **fmt** uses Tailwind's own order (`getClassOrder`), the order prettier-plugin-tailwindcss produces:
  `"p-2 flex hover:p-4 mt-1"` → `"mt-1 flex p-2 hover:p-4"`. In `tw_fmt!` each run of classes
  between placeholders is sorted, the placeholders stay where they are, and the literal's whitespace
  and line breaks are kept. Literals with escape sequences (`\t`) are left as written. Arbitrary
  properties come first in that order (`"[inset:unset] max-h-none"`), which can look odd.
- **inline** writes the file named by `"inline"` in the config. Including it in the Tailwind input
  together with `@source not` for the `.rs` files makes Tailwind generate exactly the checked
  classes, and nothing for words in legacy class strings (no new emission hazards). The trade-off:
  the file must be regenerated whenever a literal changes (`cargo tw inline --check` in CI), and
  classes passed through `unchecked(…)` are no longer generated. A class with a brace
  (`content-['{}']`) can't be used with it: Tailwind expands braces in `@source inline(…)`, so
  `cargo tw inline` reports such a class as an error.
- **lint** finds the string literals of an element's (`div { … }`) `class:` value: the string right
  after `class:`, and those in the branches of a conditional
  (`class: if full { "w-full" } else { "w-4" }`, `match`, `.then_some("…")`). A value that is a macro
  call (`tw!`, `tw_fmt!`, `format!`) is not reported, nor is an empty string. A component's `class`
  prop (`Card { class: "…" }`) may take a plain string, so it is left out. `class: "{x} p-2"` (rsx formatting)
  counts too: move it to `tw_fmt!`.
- **migrate** rewrites `class: "flex p-2"` to `class: tw!("flex p-2")` and adds `use tailwind_typed::tw;`
  where missing. Strings that fail the check (legacy classes, typos) or use rsx formatting are listed
  and left alone. In a conditional value every branch string is wrapped
  (`if full { tw!("w-full") } else { tw!("") }`) or none is: wrapping only some would give the
  branches different types, so a value with a branch that is not a string
  (`else { props.class.as_str() }`) is left alone too. So are the `class:` attributes of an element
  that has several, which rsx only merges as plain strings: combine them in one `tw_fmt!`.
  Run `cargo tw fmt` afterwards to sort them. It doesn't edit `Cargo.toml`: it lists the crates
  that use `tw!` and don't depend on `tailwind-typed` yet (`migrate --check` lists them too). In a
  crate of several projects, a string is wrapped only if it passes in each. A plain string is also what makes
  Tailwind emit a class, so where the manifest has emission hazards, the strings that are the only
  plain spelling of such a class are left alone too: wrapped, the next manifest would report the
  `tw!` use as the first to emit it. Fix the legacy rule or allow the class, then migrate again.
- **verify** checks the class lists of the literals against the manifest as the macros do, and lists
  every error as `file:line:column`. A build stops at the first crate with an error, and doesn't
  check the crates that depend on it, so after a theme change or an upgrade `cargo check` shows only
  some of them. `--fix` writes the class where an arbitrary value has exactly one name
  (`"flex h-[1rem]"` → `"flex h-4"`), then lists what is left; with two (`max-w-[18rem]` is
  `max-w-72` or `max-w-2xs`) the choice is yours. A string inside a format string's placeholder, or
  a literal with escape sequences, is listed but not written. What the build checks with the
  values of consts (`{BASE}`'s classes, conflicts across `tw_fmt!` parts) is not checked here, nor
  are the placeholders themselves: a `tw!` placeholder that isn't a const path, one that isn't Rust,
  a `tw_fmt!` argument that is missing or unused.
  Run `cargo tw fmt` after `--fix`: the named class may sort elsewhere.
- **dead** is a candidate list, not a deletion list. Classes inside `tw!` literals don't count as
  uses (those are Tailwind's), except legacy classes allowed by `allow_legacy_classes`. Classes
  assembled at runtime (`format!`, derive macros that build class names from a prefix) are reported
  although they're used.

Node is needed for `install`, and for `init`, `manifest`, `fmt` and `dead`: they ask Tailwind's design system or parse
the legacy CSS with PostCSS. `inline`, `lint` and `verify` are pure Rust, and so is `migrate` unless the
manifest has emission hazards.

## Editor support

The [Tailwind CSS IntelliSense](https://marketplace.visualstudio.com/items?itemName=bradlc.vscode-tailwindcss)
extension completes and previews classes inside the macros with this in `.vscode/settings.json`:

```json
{
  "tailwindCSS.includeLanguages": { "rust": "html" },
  "tailwindCSS.experimental.classRegex": [
    ["tw(?:_fmt)?!\\(([^)]*)\\)", "\"([^\"]*)\""],
    ["#\\[tw\\(([^)]*)\\)\\]", "\"([^\"]*)\""]
  ]
}
```

rust-analyzer shows the macros' errors as you type, except the checks that need a full build (see
above).

## Compile time

Proc macros and their dependencies build without optimization by default. Checking is fast enough
either way, but with optimization reading the manifest drops from ~50 ms to ~4 ms per crate:

```toml
[profile.dev.build-override]
opt-level = 3
```

## Limits

- In Dioxus, `class: "flex p-2"` is part of the element's static template, and `class: tw!("flex p-2")`
  is an expression. Two consequences:
  - Hot reload: editing a plain class string under `dx serve` updates the page in place. Editing
    a `tw!` literal is a code change: `dx` rebuilds and reloads the page, and the app's state is
    lost. (Measured with dx 0.7.3; `--hot-patch` was not tested.)
  - Runtime: Dioxus allocates the class string and compares it with the previous one each time the
    element renders, like for any attribute that isn't a literal. Measured natively on an M-series Mac: 0.12 µs more
    per element per render (0.6 ms for a list of 5,000), nothing written to the DOM.
- Error spans cover the whole string literal, because stable Rust can't point inside one. The
  message repeats the literal and underlines the offending class.
- Conflicts across `tw_fmt!` parts are compile errors for literal branches, `const`s and `TwVariant`
  placeholders (see above); the `TwVariant` check only runs in a full build. Other parts are checked
  at runtime, in debug builds only, and only on the values that actually occur.
- `tw!` placeholders must be consts a `const` item can name: not `Self::X` or a generic `T::X`.
- `{` and `}` start and end placeholders. A brace inside a class (`content-['{']`), and anything
  inside a quoted string in a class (`content-['{}']`), is a character of it, and `{{`/`}}` stay as
  written: the class is the one Tailwind finds in the source. A placeholder glued to a class
  (`p-{n}`) is an error.
- The manifest isn't embedded anywhere. An unused function's `include_bytes!` only makes cargo
  rebuild when it changes. Measured: 200 `tw!` calls add 34 KB to a debug rlib and nothing to the
  native or wasm binary.
- Conflicts are detected when two classes in the *same literal and variant context* set exactly
  the same properties. This is the rule Tailwind IntelliSense uses. `p-2 px-4` is not a conflict.
  Writing a class twice in one literal is an error; the same class in two `tw_fmt!` parts is not.
- Legacy collisions cover classes that legacy selectors put on elements. Cascade effects from element
  or descendant selectors (`* { letter-spacing: normal }`) are out of reach.
- A rare arbitrary value whose type signature matches no probe sample is accepted, with its
  properties unknown. It then never takes part in conflict detection.

## Development

`cargo test --workspace --all-features` runs everything; the tests of `cargo tw` run the generator, so
they need Node and npm (the generator is installed once, into `target/`). What the tests are:

- `tailwind-typed-core/tests/exact.rs` compares the checker with real Tailwind: every class of
  `tests/fixture/{corpus,variants,edge}.txt` against Tailwind's own answer in `exact.json` (CI
  regenerates it, and repeats the comparison for each tested Tailwind version). `edge.txt` is written
  by hand: a class goes in when the checker agrees with every tested Tailwind about it.
- `tailwind-typed/tests/ui` is what the macros accept and the errors they report (trybuild);
  `tests/projects.rs` builds crates outside the repository, which find their manifest as a user's do.
- `cargo-tw/tests/cli.rs` runs the binary on projects in a temporary directory.

CI also fails on a function that is complex and not tested to match: its CRAP score
(`complexity² × (1 − coverage)³ + complexity`) is over the threshold in `.cargo-crap.toml`. To see
the scores, with [cargo-llvm-cov](https://github.com/taiki-e/cargo-llvm-cov) and
[cargo-crap](https://crates.io/crates/cargo-crap) installed:

```sh
cargo llvm-cov --workspace --all-features --lcov --output-path target/lcov.info
cargo crap --workspace --lcov target/lcov.info
```

## License

MIT, see [LICENSE](LICENSE).
