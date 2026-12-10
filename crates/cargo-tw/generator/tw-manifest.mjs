#!/usr/bin/env node
// Generates tw-manifest.json: everything the `tw!` macro knows, derived from
// the pinned Tailwind design system and the project's legacy CSS. Nothing here
// is a hand-written table of utilities; every fact comes from asking Tailwind.
//
//   node tw-manifest.mjs [config.json]            write the manifest
//   node tw-manifest.mjs [config.json] --check    exit 1 if it is stale
//   node tw-manifest.mjs [config.json] --report   also list legacy elements Tailwind already styles
//   node tw-manifest.mjs [config.json] --resolve  read candidates (one per
//        line) on stdin, print what Tailwind really does with each as JSON
//        (used by the Rust tests to verify the macro's approximations)
//   node tw-manifest.mjs [config.json] --order    read a JSON array of class
//        lists on stdin, print each sorted in Tailwind's canonical order
//        (classes Tailwind doesn't know first, as prettier-plugin-tailwindcss does)
//   node tw-manifest.mjs [config.json] --wrap     read {file: [[start, end], …]}
//       (byte ranges of class strings) on stdin, print the collisions as they
//       would be with those strings wrapped in tw!
//   node tw-manifest.mjs [config.json] --legacy-classes  print the classes the
//        legacy CSS selectors put on elements, as a JSON array
//
// `cargo tw` runs it with CARGO_TW set to its own binary, which the manifest
// (also `--check`, `--report`, `--wrap`) needs when Rust sources that Tailwind
// scans have tw! literals: see `classLiterals`.
import * as tailwind from 'tailwindcss'
import { Scanner } from '@tailwindcss/oxide'
import postcss from 'postcss'
import selectorParser from 'postcss-selector-parser'
import { spawnSync } from 'node:child_process'
import fs from 'node:fs'
import path from 'node:path'
import { createRequire } from 'node:module'
import { pathToFileURL } from 'node:url'
import { canonical, contentHash, legacyFacts } from './legacy-facts.mjs'

const require = createRequire(import.meta.url)
const MANIFEST_VERSION = 6

const args = process.argv.slice(2)
const flags = new Set(args.filter((a) => a.startsWith('--')))
// A flag that isn't one of these would be a full run, which writes the manifest.
const FLAGS = ['--check', '--report', '--resolve', '--order', '--wrap', '--legacy-classes']
for (const flag of flags) if (!FLAGS.includes(flag)) fail(`unknown flag ${flag}`)
const configPath = path.resolve(args.find((a) => !a.startsWith('--')) ?? 'tailwind-typed.json')
const configDir = path.dirname(configPath)
const config = JSON.parse(fs.readFileSync(configPath, 'utf8'))
const resolvePath = (p) => {
  if (!p.startsWith('~/')) return path.resolve(configDir, p)
  if (!process.env.HOME) fail(`"${p}" is under the home directory, but HOME is not set`)
  return path.resolve(process.env.HOME, p.slice(2))
}

const twVersion = JSON.parse(fs.readFileSync(require.resolve('tailwindcss/package.json'), 'utf8')).version
if (config.tailwind_version && config.tailwind_version !== twVersion) {
  fail(`config pins tailwind ${config.tailwind_version} but the generator has tailwindcss@${twVersion}; ` +
    `use the tailwind-typed release that pins the Tailwind version your build uses`)
}

// Tailwind's design-system API is unstable (`__unstable__`), so a Tailwind
// release may change it. Say so, instead of failing somewhere inside.
const TESTED = ['4.1', '4.2', '4.3'] // minors the checker is verified against (tests/exact.rs in CI)
const unsupported = (what) => fail(`tailwindcss@${twVersion} ${what}; this tailwind-typed works with Tailwind ` +
  `${TESTED.join(', ')}. Pin one of those in "tailwind_version", or update tailwind-typed`)
const { __unstable__loadDesignSystem, compile } = tailwind
if (typeof __unstable__loadDesignSystem !== 'function' || typeof compile !== 'function') {
  unsupported('has no `__unstable__loadDesignSystem`')
}
if (!TESTED.includes(twVersion.split('.').slice(0, 2).join('.'))) {
  console.error(`warning: tailwind-typed is tested with Tailwind ${TESTED.join(', ')}; ${twVersion} is not among them. ` +
    `The manifest may be wrong or incomplete: compare with your build, and update tailwind-typed when it supports ${twVersion}`)
}

const inputPath = resolvePath(config.input)
const outPath = resolvePath(config.manifest ?? 'tw-manifest.json')

// Every project file the manifest is derived from, so the macro can tell when
// the manifest is stale. Files from node_modules belong to a package version
// (and the pinned Tailwind), not to the project. `inline` is excluded: it
// lists the checked classes, which never changes what the manifest says.
const inputs = new Set()
const inlinePath = config.inline ? resolvePath(config.inline) : null
const tracked = (abs) => !abs.split(path.sep).includes('node_modules') && abs !== inlinePath
const track = (file) => {
  const abs = path.resolve(file)
  if (tracked(abs)) inputs.add(abs)
}
track(inputPath)
// The legacy stylesheets are tracked by what the manifest takes from them
// (legacy-facts.mjs), not by their bytes: see `legacy` in the manifest.
const legacyFiles = (config.legacy ?? []).map((file) => path.resolve(resolvePath(file)))
// The config fields the manifest is derived from (`lint` or `inline` don't
// change it), recorded as they are; the macro compares them with the config.
const CONFIG_FIELDS = ['input', 'legacy', 'bans', 'extra_vars', 'allow_collisions', 'allow_legacy_classes', 'tailwind_version']

// `@import "pkg"` / `@plugin "pkg"` resolve from the importing file, like a bundler.
const requireFrom = (base) => createRequire(path.join(base, 'noop.js'))
const resolveFrom = (id, base) =>
  id.startsWith('.') || path.isAbsolute(id) ? path.resolve(base, id) : requireFrom(base).resolve(id)
function resolveCss(id, base) {
  if (id === 'tailwindcss') return require.resolve('tailwindcss/index.css')
  if (id.startsWith('tailwindcss/')) return require.resolve(id)
  // `@import "theme.css"` is a file next to the importer when there is one
  // (like Tailwind's own resolver, which prefers relative paths for CSS).
  const relative = path.resolve(base, id)
  if (fs.statSync(relative, { throwIfNoEntry: false })?.isFile()) return relative
  // A bare package name: its `style` entry, if it has one.
  const [scope, name] = id.split('/')
  if (id === (id.startsWith('@') ? `${scope}/${name}` : scope) && !id.startsWith('.')) {
    try {
      const pkgJson = requireFrom(base).resolve(`${id}/package.json`)
      const style = JSON.parse(fs.readFileSync(pkgJson, 'utf8')).style
      if (style) return path.resolve(path.dirname(pkgJson), style)
    } catch {}
  }
  return resolveFrom(id, base)
}
const loadOptions = {
  base: path.dirname(inputPath),
  async loadStylesheet(id, base) {
    const file = resolveCss(id, base)
    track(file)
    return { path: file, content: fs.readFileSync(file, 'utf8'), base: path.dirname(file) }
  },
  // `@plugin "…"` and `@config "…"` (JavaScript)
  async loadModule(id, base) {
    const file = resolveFrom(id, base)
    track(file)
    const mod = await import(pathToFileURL(file).href)
    return { path: file, module: mod.default ?? mod, base: path.dirname(file) }
  },
}
const inputCss = fs.readFileSync(inputPath, 'utf8')
const ds = await __unstable__loadDesignSystem(inputCss, loadOptions)
for (const api of ['candidatesToCss', 'getClassList', 'getClassOrder', 'getVariants']) {
  if (typeof ds[api] !== 'function') unsupported(`has no design system \`${api}\``)
}
if (typeof ds.utilities?.keys !== 'function' || typeof ds.variants?.kind !== 'function' || typeof ds.theme?.entries !== 'function') {
  unsupported('has a different design system (utilities, variants or theme)')
}

// ---------------------------------------------------------------------------
// Candidate → set of "property keys" it sets. A key is the CSS property, or
// `<nested selector/at-rule>{property}` when the utility nests (space-x-*), so
// `space-x-2` and `ms-2` don't look like they conflict.

// Asked once per candidate: sections 1, 2 and 6 ask about the same classes.
// Callers share the answer, so none may change it.
const declsAnswers = new Map()
/** @returns {{key: string, prop: string, value: string, important: boolean}[] | null} */
function decls(candidate) {
  if (!declsAnswers.has(candidate)) declsAnswers.set(candidate, declsOf(candidate))
  return declsAnswers.get(candidate)
}
function declsOf(candidate) {
  const css = ds.candidatesToCss([candidate])[0]
  if (!css) return null
  const out = []
  const root = postcss.parse(css)
  const atRule = (c) => `@${c.name} ${c.params}`.trim()
  // Inside the candidate's own rule: nested rules and at-rules are context.
  const walk = (n, ctx) => {
    for (const c of n.nodes ?? []) {
      if (c.type === 'decl') {
        out.push({ key: ctx.length ? `${ctx.join(' ')}{${c.prop}}` : c.prop, prop: c.prop, value: c.value, important: !!c.important })
      } else if (c.type === 'rule') walk(c, [...ctx, c.selector.replace(/\s+/g, ' ')])
      else if (c.type === 'atrule') walk(c, [...ctx, atRule(c)])
    }
  }
  // Outside it: Tailwind 4.1 nests variant at-rules in the rule
  // (`.md\:flex { @media … { … } }`), 4.2+ hoists them around it
  // (`@media … { .md\:flex { … } }`). Both give the key `@media …{display}`.
  const outer = (n, ctx) => {
    for (const c of n.nodes ?? []) {
      if (c.type === 'rule') walk(c, ctx)
      else if (c.type === 'atrule' && !/^(property|keyframes|-\w+-keyframes)$/.test(c.name)) outer(c, [...ctx, atRule(c)])
    }
  }
  outer(root, [])
  return out
}

const ok = (c) => ds.candidatesToCss([c])[0] != null
const functionalRoots = ds.utilities.keys('functional')
const propSets = []
const propSetIndex = new Map()
const keysOf = (ds_) => [...new Set(ds_.map((d) => d.key))].sort()
function intern(ds_) {
  if (!ds_) return null
  const keys = keysOf(ds_)
  const id = keys.join('\n')
  if (!propSetIndex.has(id)) { propSetIndex.set(id, propSets.length); propSets.push(keys) }
  return propSetIndex.get(id)
}
const props = (candidate) => intern(decls(candidate))

if (flags.has('--resolve')) {
  const lines = fs.readFileSync(0, 'utf8').split('\n').map((l) => l.trim()).filter(Boolean)
  const out = {}
  for (const c of lines) {
    // Tailwind's CSS for a class it should have refused (`w-['a]`) may not parse.
    let d
    try { d = decls(c) } catch (e) { fail(`\`${c}\`: ${e.message}`) }
    out[c] = d ? keysOf(d) : null
  }
  await emit(JSON.stringify(out, null, 1) + '\n')
}

if (flags.has('--order')) {
  const lists = JSON.parse(fs.readFileSync(0, 'utf8'))
  const sorted = lists.map((list) => ds.getClassOrder(list)
    .map(([cls, order], i) => ({ cls, order, i }))
    .sort((a, b) => a.order === b.order ? a.i - b.i
      : a.order === null ? -1 : b.order === null ? 1
      : a.order < b.order ? -1 : 1)
    .map((x) => x.cls))
  await emit(JSON.stringify(sorted) + '\n')
}

// ---------------------------------------------------------------------------
// A. CSS custom properties: @theme (incl. Tailwind's defaults) + legacy :root.

const vars = {}
for (const [name, { value }] of ds.theme.entries()) vars[name] = value.replace(/\s+/g, ' ')
// The values a custom property is given anywhere but where `vars` has its value
// from: under a selector, in a media query, in a later rule. One that differs
// makes the property one without a value of its own (`vars_overridden`).
const elsewhere = new Map() // name -> Set(value)
const alsoSet = (prop, value) => {
  if (!elsewhere.has(prop)) elsewhere.set(prop, new Set())
  elsewhere.get(prop).add(value.replace(/\s+/g, ' '))
}

// ---------------------------------------------------------------------------
// B. Legacy CSS: what its selectors put on elements (compared with Tailwind in section 4).

const localVars = new Set()
const readVars = new Set() // custom properties some legacy rule reads with var()
const legacySimple = new Map() // class -> Map(prop -> {value, important})
const legacyOther = new Map() // class -> [{selector, decls}] for every other selector that matches elements with it
// Legacy text as the manifest quotes and compares it: whitespace and comments
// as the hash of the stylesheet reads them (section 5), so that a change the
// hash doesn't see changes nothing here.
const flat = (text) => canonical(text) ?? text
for (const file of legacyFiles) {
  // `map: false`: a source map in the stylesheet (or the one it names) is not read.
  const root = postcss.parse(fs.readFileSync(file, 'utf8'), { from: file, map: false })
  root.walkDecls((d) => { for (const [, v] of flat(d.value).matchAll(/var\(\s*(--[\w-]+)/g)) readVars.add(v) })
  root.walkRules((rule) => {
    const ctx = []
    for (let p = rule.parent; p && p.type !== 'root'; p = p.parent) {
      if (p.type === 'atrule') ctx.unshift(flat(`@${p.name} ${p.params}`))
      if (p.type === 'rule') ctx.unshift(flat(p.selector))
    }
    if (ctx.some((c) => /^@(-\w+-)?keyframes/.test(c))) return
    for (const sel of rule.selectors) {
      if (ctx.length === 0 && sel.trim() === ':root') {
        // The first value is the one `vars` has (a theme's before a stylesheet's):
        // a browser takes another, so a later one that differs is an override.
        rule.walkDecls(/^--/, (d) => { if (d.prop in vars) alsoSet(d.prop, flat(d.value)); else vars[d.prop] = flat(d.value) })
        continue
      }
      // Set somewhere other than :root (`.progress { --size: … }`): defined,
      // but its value depends on the element, so it carries no value.
      rule.walkDecls(/^--/, (d) => { alsoSet(d.prop, flat(d.value)); if (!(d.prop in vars)) localVars.add(d.prop) })
      const ast = selectorParser().astSync(sel)
      const nodes = ast.nodes[0]?.nodes ?? []
      const simple = ctx.length === 0 && nodes.length === 1 && nodes[0].type === 'class'
      const ruleDecls = new Map()
      rule.each((d) => { if (d.type === 'decl') ruleDecls.set(d.prop, { value: flat(d.value), important: !!d.important }) })
      const positive = new Set()
      ast.walkClasses((c) => {
        // `.card:not(.bg-transparent)` doesn't match elements with the class
        for (let p = c.parent; p; p = p.parent) if (p.type === 'pseudo' && p.value === ':not') return
        positive.add(c.value)
      })
      for (const cls of positive) {
        if (simple) {
          const m = legacySimple.get(cls) ?? new Map()
          for (const [k, v] of ruleDecls) m.set(k, v)
          legacySimple.set(cls, m)
        } else {
          const list = legacyOther.get(cls) ?? []
          list.push({ selector: [...ctx, flat(sel)].join(' → '), decls: ruleDecls })
          legacyOther.set(cls, list)
        }
      }
    }
  })
}

// Classes the legacy selectors put on elements (`cargo tw dead`); exits
// before the expensive probing below.
const legacyClasses = [...new Set([...legacySimple.keys(), ...legacyOther.keys()])].sort()
if (flags.has('--legacy-classes')) {
  await emit(JSON.stringify(legacyClasses) + '\n')
}

const compiled = await compile(inputCss, loadOptions) // for its @source list

// What the input stylesheet itself sets outside `@theme` (`.dark { --color-bg: … }`,
// `@layer base { :root { … } }`) is another value too. Not Tailwind's own
// `@layer theme`, where the theme's values are written out, some in other words.
postcss.parse(compiled.build([]), { map: false }).walkDecls(/^--/, (d) => {
  for (let p = d.parent; p && p.type !== 'root'; p = p.parent) {
    if (p.type !== 'atrule') continue
    if (/^(-\w+-)?keyframes$|^property$/.test(p.name) || (p.name === 'layer' && p.params === 'theme')) return
  }
  alsoSet(d.prop, d.value)
})

function realPath(f) { try { return fs.realpathSync(f) } catch { return path.resolve(f) } }

// What the build's Tailwind scans for class names: its `@source` list, and the `source(…)` of the import.
const sources = [...compiled.sources]
if (compiled.root && compiled.root !== 'none') sources.push({ ...compiled.root, negated: false })

// Tailwind reads every file under its sources, this tool's too when they are
// there: the built CSS then has every class the manifest lists (all of
// Tailwind, megabytes) and each class a config names, and the scan below would
// read its own previous answer. So that is an error, with the fix.
{
  // Without `source(…)` Tailwind also scans the directory it is run in, which
  // isn't known here: taken to be the config's or the input's.
  const auto = compiled.root === null
    ? [...new Set([configDir, path.dirname(inputPath)])].map((base) => ({ base, pattern: '**/*', negated: false }))
    : []
  // A manifest that isn't written yet is scanned once it is.
  const placeholder = !flags.has('--check') && !fs.existsSync(outPath)
  if (placeholder) fs.writeFileSync(outPath, '')
  let files
  try { files = new Scanner({ sources: [...sources, ...auto] }).files } finally { if (placeholder) fs.rmSync(outPath) }
  // By name (another project's too), and this project's own under whatever name they have.
  const names = new Set(['tw-manifest.json', 'tailwind-typed.json'])
  const own = new Map([outPath, configPath].map((f) => [path.basename(f), realPath(f)]))
  const found = files.filter((f) => names.has(path.basename(f)) || own.get(path.basename(f)) === realPath(f)).sort()
  if (found.length) {
    // One `@source not` per file name: the file, or all of that name under the directory they share.
    const inputDir = realPath(path.dirname(inputPath))
    const byName = new Map()
    for (const f of found.map(realPath)) byName.set(path.basename(f), [...(byName.get(path.basename(f)) ?? []), path.dirname(f)])
    const lines = [...byName].map(([name, dirs]) => {
      let shared = dirs[0]
      while (!dirs.every((d) => d === shared || d.startsWith(shared + path.sep))) shared = path.dirname(shared)
      const rel = path.relative(inputDir, shared).split(path.sep).join('/')
      const dir = rel === '' ? '.' : rel.startsWith('.') ? rel : `./${rel}`
      return `  @source not "${dir}/${dirs.length > 1 ? '**/' : ''}${name}";`
    })
    const here = (f) => path.relative(process.cwd(), f) || f
    fail(`Tailwind reads these files for class names, so the CSS it builds has every class they name ` +
      `(for a manifest: every Tailwind class, some megabytes):\n${found.map((f) => `  ${here(f)}`).join('\n')}\n` +
      `Exclude them: add to ${here(inputPath)}\n${lines.join('\n')}\nand run \`cargo tw manifest\` again`)
  }
}

// ---------------------------------------------------------------------------
// 1. Every class Tailwind suggests (theme-backed values, static utilities).

const classes = {}
// low bit: the class takes a modifier (bg-red-500/50, text-sm/6)
const encode = (p, takesModifier) => p * 2 + (takesModifier ? 1 : 0)
// A class the list leaves out, if Tailwind generates something for it.
const unlisted = (name) => {
  if (classes[name] !== undefined) return
  const p = props(name)
  if (p !== null) classes[name] = encode(p, ok(`${name}/50`))
}
// Words to try as a modifier (section 2): the ones the list names
// (`text-sm/tight`) and the last word of every class (`text-sm/none`, as in
// `leading-none`, is not named).
const modifierWords = new Set()
for (const [name, meta] of ds.getClassList()) {
  const p = props(name)
  if (p === null) continue
  // The metadata misses some modifiers (`shadow/20` is valid) and names some
  // that the class doesn't take (`shadow-inherit/50`), so each is asked.
  classes[name] = encode(p, ok(`${name}/50`) || (meta.modifiers ?? []).some((m) => ok(`${name}/${m}`)))
  for (const word of [...(meta.modifiers ?? []), name.slice(name.lastIndexOf('-') + 1)]) {
    // Not a number: that is a bare value (`text-sm/6`), which `modifierFacts` asks about.
    if (/^[a-z\d][\w-]*$/i.test(word) && !/^\d+$/.test(word)) modifierWords.add(word)
  }
}

// Static utilities getClassList() leaves out (deprecated ones: `break-words` in 4.3).
for (const name of ds.utilities.keys('static')) unlisted(name)

// Names it leaves out (`max-w-screen-sm`, from `--breakpoint-sm`; `filter-none`;
// `@container-size`): every root is asked about every name the theme has and
// the last word of every class. `--font-weight-bold` gives `weight-bold` and
// `bold`: where its namespace ends is the utility's to say.
{
  const names = new Set(modifierWords)
  for (const [key] of ds.theme.entries()) {
    const name = key.slice(2)
    if (name.includes('--')) continue // `--text-sm--line-height`: part of `--text-sm`
    for (let i = name.indexOf('-'); i >= 0; i = name.indexOf('-', i + 1)) names.add(name.slice(i + 1))
  }
  // Not a number: that is a bare value, which section 2 asks about.
  const values = [...names].filter((v) => v !== '' && !/^[\d.]+%?$/.test(v))
  for (const root of functionalRoots) for (const v of values) unlisted(`${root}-${v}`)
}

// A percentage that only some range of is accepted (`font-stretch-73%`: 50% to
// 200%), where section 2 finds that `13%` is not: each one that is.
for (const root of functionalRoots) {
  const listed = Object.keys(classes).some((c) => c.startsWith(`${root}-`) && /^\d+%$/.test(c.slice(root.length + 1)))
  if (listed && !ok(`${root}-13%`)) for (let n = 0; n <= 1000; n++) unlisted(`${root}-${n}%`)
}

const classNames = Object.keys(classes)

// The root a class belongs to, as the checker's `longest_root`: the class
// itself (`shadow`) or the longest root it starts with (`border-t` of `border-t-2`).
const isRoot = new Set(functionalRoots)
function rootOf(name) {
  const n = name.replace(/^-/, '')
  if (isRoot.has(n)) return n
  for (let i = n.lastIndexOf('-'); i > 0; i = n.lastIndexOf('-', i - 1)) {
    if (isRoot.has(n.slice(0, i))) return n.slice(0, i)
  }
  return null
}
// root -> what the classes of it that take a modifier set (-> the first such class)
const modifiable = new Map()
for (const name of classNames) {
  const root = classes[name] % 2 ? rootOf(name) : null
  if (root === null) continue
  if (!modifiable.has(root)) modifiable.set(root, new Map())
  const set = classes[name] >> 1
  if (!modifiable.get(root).has(set)) modifiable.get(root).set(set, name)
}

// The `/modifier` forms `c` takes, and what it sets with one where that
// differs (`text-[3px]/6` also sets `line-height`).
function modifierFacts(c) {
  const takes = (modifier) => ok(`${c}/${modifier}`)
  // `end-4/37` is a fraction (as `end-7/9` is), not `end-4` with a modifier.
  // (`bg-linear-45/9` is one with a modifier: any word is.)
  const fraction = /-\d+$/.test(c) && ok(c.replace(/\d+$/, '7/9')) && !takes('zz')
  const m = { int: !fraction && takes('37'), decimal: takes('37.5'), arb: takes('[0.3]'), var: takes('(--x)') }
  // Not only a multiple of 0.25
  if (takes('37.3')) m.any_decimal = true
  // Any word: a color space (`bg-linear-to-r/oklch`), a container's name (`@container/sidebar`)
  if (takes('zz')) m.any_word = true
  // …with any character (Tailwind 4.1.18 and later: ASCII only)
  if (m.any_word && takes('é')) m.non_ascii = true
  m.named = m.any_word ? [] : [...modifierWords].filter(takes).sort()
  const modifier = [...(fraction ? [] : ['50']), ...m.named, '[0.3]', '(--x)'].find(takes)
  const [without, to] = [props(c), modifier === undefined ? null : props(`${c}/${modifier}`)]
  if (to !== null && to !== without) m.to = to
  return m
}

// ---------------------------------------------------------------------------
// 2. Functional utilities accept open-ended values (p-13, w-7/9, bg-[#abc],
// px-(--x), bg-red-500/37) that no list can enumerate. Probe each root with
// one sample per value shape; the macro classifies the user's value into the
// same shapes and reuses the answer. Arbitrary values are matched by the set
// of CSS data types they satisfy (Tailwind's own inferDataType predicates,
// ported in tailwind-typed-core), so one sample per type signature suffices.

const BARE = { int: '13', zero: '0', quarter: '13.25', decimal: '13.3', fraction: '7/9', percent: '13%',
  // A fraction of multiples of 0.25 (`aspect-1.5/2`, since Tailwind 4.2)
  ratio: '7.5/9.25' }
const ARBITRARY_SAMPLES = [
  '#caedd5', 'rgb(1_2_3)', 'red', 'transparent', '3px', '-2px', '1.5rem', '0', '50%', '2', '1.5', '-1',
  '16/9', '45deg', 'url(x.png)', 'linear-gradient(red,blue)', 'center', 'top_left', 'cover', 'auto',
  'none', 'serif', 'Inter', '"Inter",sans-serif', 'small', 'larger', 'thin', '1px_2px', '1px_solid_red',
  '1_0_0', 'calc(1px+2px)', 'min(1px,2px)', 'var(--x)', 'calc(var(--x)*2)', '1fr_2fr',
  'repeat(3,minmax(0,1fr))', 'span_2/span_2', '0_1px_2px_red', 'ease-in', '200ms',
]
const DATA_TYPES = ['color', 'length', 'percentage', 'ratio', 'number', 'integer', 'url', 'position',
  'bg-size', 'line-width', 'image', 'family-name', 'generic-name', 'absolute-size', 'relative-size',
  'angle', 'vector',
  // A hint only (`bg-[size:10px]`): no value is taken to be one.
  'size']

const functional = {}
for (const root of ds.utilities.keys('functional').sort()) {
  const f = {}
  const put = (obj, key, val) => { if (val !== null) (f[obj] ??= {})[key] = val }
  for (const [shape, v] of Object.entries(BARE)) {
    put('bare', shape, props(`${root}-${v}`))
    put('neg', shape, props(`-${root}-${v}`))
  }
  // Which value shapes take a modifier: border-[red]/50 does, border-2/50 doesn't
  // (and `alone`, below: the root on its own, `shadow/50`)
  // (a modifier of any form: `end-13.25/[0.3]` is taken since Tailwind 4.2, `end-13.25/50` is not)
  f.mod_ok = [
    ...Object.entries(BARE)
      .filter(([, v]) => !v.includes('/') && ['50', '[0.3]', '(--x)'].some((md) => ok(`${root}-${v}/${md}`)))
      .map(([s]) => s),
    ...(ok(`${root}-(--x)/50`) ? ['var'] : []),
  ]
  f.arb_mod = ARBITRARY_SAMPLES.map((s) => ok(`${root}-[${s}]/50`))
  f.arb = ARBITRARY_SAMPLES.map((s) => props(`${root}-[${s}]`))
  if (f.arb.every((x) => x === null)) delete f.arb
  // `*`: a hint that is none of the types (`font-[zz:3px]` is a weight, as no hint would say of `3px`)
  for (const [t, hint] of [...DATA_TYPES.map((t) => [t, t]), ['*', 'zz']]) {
    put('arb_typed', t, props(`${root}-[${hint}:var(--x)]`))
    put('var_typed', t, props(`${root}-(${hint}:--x)`))
  }
  // Untyped `(--x)`: Tailwind can't see the value, so it picks a fixed
  // property (bg-(--x) is background-color). The macro compares this with
  // what the variable's actual value would select.
  const v = props(`${root}-(--x)`)
  if (v !== null) f.var = v
  f.neg_arb = ARBITRARY_SAMPLES.map((s) => props(`-${root}-[${s}]`))
  if (f.neg_arb.every((x) => x === null)) delete f.neg_arb
  put('neg', 'var', props(`-${root}-(--x)`))
  // `rounded`, `shadow`: the root alone, when getClassList() leaves it out
  const alone = classes[root] === undefined ? props(root) : null
  if (alone !== null) f.alone = alone
  // Modifiers, for each set of properties that something of this root which
  // takes one sets: `shadow-md/50` (an alpha) is not `shadow-red-500/50` (an
  // opacity), nor `text-sm/6` (a line height) `text-red-500/50`.
  const takers = new Map(modifiable.get(root))
  const taker = (set, c) => { if (set != null && !takers.has(set)) takers.set(set, c) }
  for (const s of f.mod_ok) taker(s === 'var' ? v : f.bare?.[s], `${root}-${s === 'var' ? '(--x)' : BARE[s]}`)
  f.arb_mod.forEach((yes, i) => { if (yes) taker(f.arb?.[i], `${root}-[${ARBITRARY_SAMPLES[i]}]`) })
  if (alone !== null && ok(`${root}/50`)) {
    taker(alone, root)
    f.mod_ok.push('alone')
  }
  if (takers.size) {
    f.modifiers = [...takers].sort(([a], [b]) => a - b).map(([set, c]) => ({ of: set, ...modifierFacts(c) }))
  }
  if (Object.keys(f).length) functional[root] = f
}

// ---------------------------------------------------------------------------
// 3. Variants.

// What Tailwind takes of the variants below is asked of it once each: the
// questions repeat (`group-hover` for what follows `group-`, and again for
// what follows `not-` below it).
const variantAnswers = new Map()
const takes = (variant) => {
  if (!variantAnswers.has(variant)) variantAnswers.set(variant, ok(`${variant}:flex`))
  return variantAnswers.get(variant)
}
// One form of a variant that is not compound: `hover`, `data-open`, `supports-[x]`.
const leafSample = (c) => {
  const sep = c.name === '@' ? '' : '-'
  return ds.variants.kind(c.name) === 'static' ? c.name : c.values.length ? `${c.name}${sep}${c.values[0]}` : `${c.name}${sep}[x]`
}
const leafVariants = ds.getVariants().filter((c) => ds.variants.kind(c.name) !== 'compound')
const compoundVariants = ds.getVariants().filter((c) => ds.variants.kind(c.name) === 'compound')
// What may follow `parent-child-` for a compound `child`: the first variant
// that Tailwind takes there, if there is one. `group-not-hover` is nothing
// (see `nested_reject`), `group-not-active` is something.
const followers = new Map()
const follower = (parent, child) => {
  const key = `${parent.name}-${child.name}`
  if (!followers.has(key)) followers.set(key, leafVariants.map(leafSample).find((x) => takes(`${key}-${x}`)) ?? null)
  return followers.get(key)
}
// Whether the variant `child` may follow `parent-`.
const follows = (parent, child) => ds.variants.kind(child.name) === 'compound'
  ? follower(parent, child) !== null
  : takes(`${parent.name}-${leafSample(child)}`)

const variants = ds.getVariants().map((v) => {
  const sep = v.name === '@' ? '' : '-'
  const kind = ds.variants.kind(v.name)
  return {
    name: v.name,
    kind,
    values: v.values,
    // `data-[open]`, `group-[.x]`: bracketed argument accepted
    arbitrary: v.isArbitrary && ok(`${v.name}${sep}[open]:flex`),
    // `data-open`, `supports-grid`: any bare word accepted
    bare_word: ok(`${v.name}${sep}zz:flex`),
    // …except one with these characters (4.1.5 accepts `supports-a@b`, later versions
    // don't); `é` is asked for every character that is not ASCII
    bare_reject: kind === 'functional' ? [...'!#$%&*+,.;=?@^`|~\'"\\<>é'].filter((ch) => !ok(`${v.name}${sep}a${ch}b:flex`)).join('') : '',
    // `data-*`/`aria-*` in 4.3: the value must form a valid attribute selector
    attr: kind === 'functional' && ok(`${v.name}${sep}[x]:flex`) && !ok(`${v.name}${sep}[.x]:flex`),
    // `nth-3`: any bare integer accepted
    bare_number: ok(`${v.name}${sep}3:flex`),
    // `group-hover/item`, `@md/sidebar`
    named: ok(`${v.name}${sep}${kind === 'compound' ? 'hover' : v.values[0]}/item:flex`),
    // `not-group-hover/item`: a name after a compound variant that takes none
    // is the name of the variant after it (not in Tailwind 4.1.5, in 4.1.18)
    forwards_name: kind === 'compound' && !ok(`${v.name}-hover/item:flex`)
      ? compoundVariants.some((c) => follower(v, c) !== null && ok(`${v.name}-${c.name}-${follower(v, c)}/item:flex`)) : undefined,
    // `group-[@media_print]` is nothing where `not-[@media_print]` is something:
    // what is in the brackets must be a selector
    arbitrary_rule_only: kind === 'compound' ? ok(`${v.name}-[.x]:flex`) && !ok(`${v.name}-[@media_print]:flex`) : undefined,
    // compound variants (`group-*`, `not-*`): which variants may follow
    children: kind === 'compound' ? ds.getVariants().filter((c) => follows(v, c)).map((c) => c.name) : undefined,
    // …and which of those may not once `name-` itself follows a compound
    // variant that takes each alone: `not-hover` and `group-hover` are
    // something, `group-not-hover` is nothing (`hover` is a rule inside a
    // media query, and what `not-` makes of that can't be wrapped again).
    // Asked with the first such compound variant: they agree (tests/exact.rs
    // compares every pair), and asking each is most of the questions.
    nested_reject: kind === 'compound' ? leafVariants.filter((x) => {
      const s = leafSample(x)
      if (!takes(`${v.name}-${s}`)) return false
      const parent = compoundVariants.find((p) => takes(`${p.name}-${s}`) && follows(p, v))
      return parent !== undefined && !takes(`${parent.name}-${v.name}-${s}`)
    }).map((x) => x.name) : undefined,
  }
})


// ---------------------------------------------------------------------------
// 4. Legacy collisions: Tailwind's rule vs the legacy rules for the same class.

const norm = (v) => v.replace(/\s+/g, ' ').replace(/\s*([(),*/+])\s*/g, '$1').trim().toLowerCase()

// Two declarations are the same if their values are textually equal after
// resolving var() through the known custom properties and evaluating simple
// calc() arithmetic. Legacy `.p-2 { padding: calc(2 * var(--space-100)) }`
// equals Tailwind's `calc(var(--spacing) * 2)` when both tokens are 0.25rem.
function resolveVars(v, local = {}, depth = 0) {
  if (depth > 10) return v
  const r = v.replace(/var\(\s*(--[\w-]+)\s*(?:,([^()]*))?\)/g, (all, name, fb) => {
    const val = local[name] ?? vars[name]
    return val !== undefined ? `(${val})` : fb !== undefined ? `(${fb.trim()})` : all
  })
  return r === v ? v : resolveVars(r, local, depth + 1)
}
const ROOT_PX = 16
function evaluate(v, local) {
  const src = norm(resolveVars(v, local)).replace(/calc\(/g, '(')
  let i = 0
  const peek = () => src[i]
  const num = () => {
    const m = /^-?\d*\.?\d+(?:e-?\d+)?(px|rem|%|deg|ms|s)?/.exec(src.slice(i))
    if (!m) throw 0
    i += m[0].length
    const n = parseFloat(m[0])
    const unit = m[1] ?? ''
    return unit === 'rem' ? { n: n * ROOT_PX, u: 'px' } : { n, u: unit }
  }
  const atom = () => {
    if (peek() === '(') { i++; const x = expr(); if (src[i++] !== ')') throw 0; return x }
    return num()
  }
  const term = () => {
    let a = atom()
    while (peek() === '*' || peek() === '/') {
      const op = src[i++]; const b = atom()
      if (op === '*') { if (a.u && b.u) throw 0; a = { n: a.n * b.n, u: a.u || b.u } }
      else { if (b.u) throw 0; a = { n: a.n / b.n, u: a.u } }
    }
    return a
  }
  const expr = () => {
    let a = term()
    while (peek() === '+' || (peek() === '-' && src[i - 1] !== '(')) {
      const op = src[i++]; const b = term()
      if (a.u !== b.u && a.n !== 0 && b.n !== 0) throw 0
      a = { n: op === '+' ? a.n + b.n : a.n - b.n, u: a.u || b.u }
    }
    return a
  }
  try { const x = expr(); if (i !== src.length) throw 0; return `${+x.n.toFixed(4)}${x.u}` } catch { return null }
}
// `local`: the legacy rule's own custom properties (`.right-2 { --right: …; right: var(--right) }`).
function sameValue(tw, legacy, local) {
  if (norm(tw) === norm(legacy)) return true
  const a = evaluate(tw, {}), b = evaluate(legacy, local)
  if (a !== null && a === b) return true
  return norm(resolveVars(tw)) === norm(resolveVars(legacy, local))
}
// Two hazards per class X that Tailwind also generates:
//  A. usage:    a Tailwind element gets legacy `.X { }` declarations too
//               (bug: legacy .font-medium adds letter-spacing; .h-1 is another scale)
//  B. emission: legacy elements carrying X get Tailwind's declarations too
//               (bug: Tailwind's .whitespace-normal made a legacy counter wrap).
//     Harmless when that legacy rule already sets the same property itself.
const collisions = {} // class -> tw! error
const emission = {} // class -> repo-level emission hazard (not a tw! error)
const emissionWhere = {} // class -> first file the scanner found it in
// Properties that only do something on a flex/grid container.
const CONTAINER_PROPS = new Set(['justify-content', 'justify-items', 'align-items', 'align-content', 'place-items',
  'place-content', 'gap', 'row-gap', 'column-gap', 'flex-direction', 'flex-wrap', 'flex-flow', 'grid-template-columns',
  'grid-template-rows', 'grid-template-areas', 'grid-auto-flow', 'grid-auto-columns', 'grid-auto-rows'])

// allow_collisions: ["cls"] (everything) or {"cls": "usage" | "emission" | "all"}
function allowed(cls) {
  const a = config.allow_collisions ?? []
  if (Array.isArray(a)) return a.includes(cls) ? 'all' : null
  const kind = a[cls] ?? null
  if (kind !== null && !['usage', 'emission', 'all'].includes(kind)) fail(`allow_collisions.${cls}: expected "usage", "emission" or "all"`)
  return kind
}

// `--wrap`: byte ranges of plain class strings that `cargo tw migrate` is about
// to wrap in tw!, per file. They are read as wrapped already.
const wrapping = new Map()
if (flags.has('--wrap')) {
  for (const [file, ranges] of Object.entries(JSON.parse(fs.readFileSync(0, 'utf8')))) wrapping.set(realPath(file), ranges)
}

// The byte ranges of the class literals (`tw!`, `tw_fmt!` with the strings in
// its arguments' branches, `#[tw]`) in those of `files` that are Rust, as
// {file: [[start, end], …]}. Rust is lexed by cargo-tw (literals.rs, as for
// `cargo tw fmt`), which is asked for them: a pattern here would also find a
// `tw!` in a comment, and not the strings in a `tw_fmt!` argument.
function classLiterals(files) {
  const rust = files.filter((file) => path.extname(file) === '.rs')
  if (!rust.length) return {}
  const cargoTw = process.env.CARGO_TW
  if (!cargoTw) {
    // Run with node alone. That is fine while no file has what looks like a
    // literal (`tw!(`, `#[tw`, with whitespace or comments between the tokens).
    const gap = String.raw`(?:\s|\/\/.*|\/\*[\s\S]*?\*\/)*`
    const literal = new RegExp(String.raw`\btw(_fmt)?${gap}!${gap}[(\[{]|#${gap}\[${gap}tw\b`)
    const first = rust.find((file) => { try { return literal.test(fs.readFileSync(file, 'utf8')) } catch { return false } })
    if (!first) return {}
    fail(`the sources seem to have tw! literals (${path.relative(configDir, first)}), which cargo-tw finds: ` +
      `run \`cargo tw manifest\`, or set CARGO_TW to the cargo-tw binary`)
  }
  const run = spawnSync(cargoTw, ['tw', 'literals'],
    { input: JSON.stringify(rust), encoding: 'utf8', stdio: ['pipe', 'pipe', 'inherit'], maxBuffer: 1 << 30 })
  if (run.status !== 0) fail(`\`${cargoTw} tw literals\` failed${run.error ? `: ${run.error.message}` : ''}`)
  return JSON.parse(run.stdout)
}

// Which classes Tailwind's own scanner (same @source config, same ignore
// rules) finds in the sources, ignoring the inside of tw! literals: those are
// the uses being checked, not pre-existing emitters.
let scanned = null
function emittedBy(cls) {
  if (scanned === null) {
    scanned = new Map()
    const scanner = new Scanner({ sources })
    scanner.scan()
    const literals = classLiterals(scanner.files)
    for (const file of scanner.files) {
      let content
      try {
        const bytes = fs.readFileSync(file)
        for (const [start, end] of wrapping.get(realPath(file)) ?? []) bytes.fill(0x20, start, end)
        for (const [start, end] of literals[file] ?? []) bytes.fill(0x20, start, end)
        content = bytes.toString('utf8')
      } catch { continue }
      const rel = path.relative(configDir, file)
      for (const { candidate } of scanner.getCandidatesWithPositions({ content, extension: path.extname(file).slice(1) })) {
        if (!scanned.has(candidate)) scanned.set(candidate, rel)
      }
    }
  }
  return scanned.get(cls) ?? null
}

const showDecl = (prop, d) => `${prop}: ${d.value}${d.important ? ' !important' : ''}`
const sharedClasses = [] // the legacy classes Tailwind has too
for (const cls of legacyClasses) {
  const tw = decls(cls)
  if (!tw) continue
  sharedClasses.push(cls)
  const twTop = tw.filter((d) => d.key === d.prop)
  const simple = legacySimple.get(cls) ?? new Map()
  const localOf = (m) => Object.fromEntries([...m].filter(([p]) => p.startsWith('--')).map(([p, l]) => [p, l.value]))
  const problems = []

  // A
  for (const [prop, l] of simple) {
    const t = twTop.find((d) => d.prop === prop)
    // An extra custom property nothing reads (`.overflow-hidden { --overflow: hidden }`) is inert.
    if (!t && prop.startsWith('--') && !readVars.has(prop)) continue
    if (!t) problems.push(`also sets \`${showDecl(prop, l)}\``)
    else if (!sameValue(t.value, l.value, localOf(simple))) {
      problems.push(`sets \`${showDecl(prop, l)}\` where Tailwind sets \`${prop}: ${t.value}\``)
    } else if (l.important && !t.important) {
      // Same value, but legacy's !important beats every Tailwind utility for
      // this property on the same element (e.g. `font-medium md:font-bold`).
      problems.push(`sets \`${showDecl(prop, l)}\`, which overrides every Tailwind \`${prop}\` utility on the element`)
    }
  }

  // B: for each legacy selector matching elements with the class, which
  // Tailwind declarations would newly apply to them.
  const targets = [...(simple.size ? [{ selector: `.${cls}`, decls: simple }] : []), ...(legacyOther.get(cls) ?? [])]
  const hits = []
  for (const { selector, decls: ld } of targets) {
    const added = twTop.filter((t) => !t.prop.startsWith('--tw-') && !ld.has(t.prop))
    if (!added.length) continue
    const containerOnly = added.every((t) => CONTAINER_PROPS.has(t.prop))
    hits.push(`\`${selector}\` (gets ${added.map((t) => `\`${t.prop}: ${t.value}\``).join(', ')}` +
      `${containerOnly ? '; matters only where that element is a flex/grid container' : ''})`)
  }

  const allow = allowed(cls)
  if (problems.length && allow !== 'usage' && allow !== 'all') {
    collisions[cls] = `legacy \`.${cls}\` ${problems.join('; ')}`
  }
  if (hits.length && allow !== 'emission' && allow !== 'all') {
    const hazard = `Tailwind's \`.${cls}\` rule also styles legacy elements: ` +
      hits.slice(0, 3).join(', ') + (hits.length > 3 ? ` (+${hits.length - 3} more)` : '')
    const where = emittedBy(cls)
    if (where) {
      // Already emitted because some source spells the class: the hazard exists
      // whether or not a tw! literal uses it, so it's a repo-level finding.
      // (The location goes to --report only: storing it would make the manifest
      // change whenever that file is edited.)
      emission[cls] = `${hazard}. Already emitted, because the sources spell it outside tw!`
      emissionWhere[cls] = where
    } else {
      // Nothing emits it yet; a tw! literal would be the first.
      const prefix = collisions[cls] ? `${collisions[cls]}; also, ` : ''
      collisions[cls] = `${prefix}${hazard}. Nothing emits it yet, so this use would be the first`
    }
  }
}

// ---------------------------------------------------------------------------
// 5. What the manifest took from each legacy stylesheet, as a hash: the rules
// of the classes Tailwind has too, the custom properties, and the names of the
// classes Tailwind may have (every class, when `tw!` accepts legacy classes).
// Other changes to the stylesheet (a source map, a rule for another class)
// leave the manifest as it is.

// Whether `name` could be a class Tailwind generates: a listed class, or one
// that starts with a functional root. As tailwind-typed-core's `may_be_class`.
function mayBeClass(name) {
  const base = name.replace(/^-/, '')
  if (Object.hasOwn(classes, name) || Object.hasOwn(functional, base)) return true
  for (let i = base.indexOf('-'); i >= 0; i = base.indexOf('-', i + 1)) {
    if (Object.hasOwn(functional, base.slice(0, i))) return true
  }
  return false
}
const legacy = {}
{
  const shared = new Set(sharedClasses)
  const allNames = config.allow_legacy_classes != null && config.allow_legacy_classes !== false
  const seen = new Set()
  // Where a stylesheet can't be read as PostCSS read it, only its bytes can
  // tell a change. It stays a legacy stylesheet: `inputs` is what the macro
  // checks and cargo follows, and such a stylesheet may be a build output
  // that isn't the current one when a crate is compiled.
  const byBytes = (file) => 'bytes:' + contentHash(fs.readFileSync(file))
  const hashed = []
  for (const file of legacyFiles) {
    // Read first: a stylesheet that is skipped has shared classes too.
    const facts = legacyFacts(fs.readFileSync(file), (n) => shared.has(n) && !!seen.add(n), (n) => allNames || mayBeClass(n))
    // A stylesheet Tailwind reads too is an input: its bytes count.
    if (!tracked(file) || inputs.has(file)) continue
    hashed.push(file)
    legacy[relToManifest(file)] = facts === null ? byBytes(file) : contentHash(facts)
  }
  // Every shared class that is written without escapes must have been seen
  // in a rule's selectors, or none of the stylesheets is read as PostCSS
  // read them.
  if (sharedClasses.some((c) => /^-?[A-Za-z_][\w-]*$/.test(c) && !seen.has(c))) {
    for (const file of hashed) legacy[relToManifest(file)] = byBytes(file)
  }
}

// ---------------------------------------------------------------------------
// 6. The value each named class of a root sets: `tracking-1` is `0.0125rem`,
// `h-4` is `1rem`, so `tracking-[0.0125rem]` is better written `tracking-1`.
// A root is here for the units whose arbitrary value it puts into each of its
// declarations as written (`tracking-[1.2345rem]` sets `letter-spacing:
// 1.2345rem`, and `--tw-tracking` to the same); a class of it when it sets the
// same properties, each to one value in such a unit, through custom properties
// that have that value on every element.

const overridden = new Set(Object.keys(vars).filter((name) => [...(elsewhere.get(name) ?? [])].some((value) => value !== vars[name])))
const extraVar = (name) => (config.extra_vars ?? []).some((p) => (p.endsWith('*') ? name.startsWith(p.slice(0, -1)) : name === p))
// `value` as a number and its unit, `{n, u}`, or null: a length, a number,
// `var(--x)` of one, and `calc()` arithmetic of them (`calc(var(--spacing) * 4)`).
function quantity(value, depth = 0) {
  const src = value.replace(/\s+/g, '')
  let i = 0
  const fail = () => { throw 0 }
  const atom = () => {
    if (src.startsWith('calc(', i) || src[i] === '(') {
      i = src.indexOf('(', i) + 1
      const x = sum()
      if (src[i++] !== ')') fail()
      return x
    }
    const ref = /^var\((--[\w.-]+)\)/.exec(src.slice(i))
    if (ref) {
      const name = ref[1]
      // One that is set elsewhere, or set only on some elements, has no one value.
      if (depth > 10 || typeof vars[name] !== 'string' || overridden.has(name) || localVars.has(name) || extraVar(name)) fail()
      i += ref[0].length
      return quantity(vars[name], depth + 1) ?? fail()
    }
    const m = /^-?(\d+\.?\d*|\.\d+)(px|rem|em)?/.exec(src.slice(i))
    if (!m) fail()
    i += m[0].length
    return { n: parseFloat(m[0]), u: m[2] ?? '' }
  }
  const product = () => {
    let a = atom()
    while (src[i] === '*' || src[i] === '/') {
      const op = src[i++]
      const b = atom()
      if (op === '*') { if (a.u && b.u) fail(); a = { n: a.n * b.n, u: a.u || b.u } }
      else { if (b.u || b.n === 0) fail(); a = { n: a.n / b.n, u: a.u } }
    }
    return a
  }
  const sum = () => {
    let a = product()
    while (src[i] === '+' || src[i] === '-') {
      const op = src[i++]
      const b = product()
      if (a.u !== b.u) fail()
      a = { n: op === '+' ? a.n + b.n : a.n - b.n, u: a.u }
    }
    return a
  }
  try { const x = sum(); return i === src.length ? x : null } catch { return null }
}
// `{n, u}` as the manifest writes it (`0.0125rem`), or null for a number that
// has no short decimal form: `aspect-video` is 16/9, which no written value is.
// (`0.3 * 3` is 0.8999999999999999 in floats, and 0.9.)
function written(q) {
  const s = String(+q.n.toPrecision(10))
  return /e/.test(s) || +s !== +q.n.toPrecision(15) ? null : `${s}${q.u}`
}
// Declarations of the candidate's own rule, none nested or `!important`.
const plain = (ds_) => !!ds_?.length && ds_.every((d) => d.key === d.prop && !d.important)
// The one value `candidate` sets every property it sets to, or null.
function oneValue(candidate) {
  const ds_ = decls(candidate)
  if (!plain(ds_)) return null
  const values = new Set(ds_.map((d) => d.value))
  return values.size === 1 ? quantity([...values][0]) : null
}
const PASS_UNITS = ['rem', 'px', 'em', '']
const namedValues = {}
{
  const passes = new Map() // root -> Map(unit -> PropSet)
  for (const root of functionalRoots) {
    const byUnit = new Map()
    for (const u of PASS_UNITS) {
      const sample = `1.2345${u}`
      const ds_ = decls(`${root}-[${sample}]`)
      if (plain(ds_) && ds_.every((d) => d.value === sample)) byUnit.set(u, intern(ds_))
    }
    if (byUnit.size) passes.set(root, byUnit)
  }
  const entry = (root) => (namedValues[root] ??= { values: {} })
  for (const name of classNames) {
    const root = rootOf(name)
    const byUnit = name.startsWith('-') ? undefined : passes.get(root)
    if (!byUnit) continue
    const q = oneValue(name)
    if (q === null || byUnit.get(q.u) !== classes[name] >> 1) continue
    const key = written(q)
    if (key !== null) (entry(root).values[key] ??= []).push(name)
  }
  // Bare multiples (`h-13` is 13 × `--spacing`), which the list has only some of.
  for (const [root, byUnit] of passes) {
    const [one, many] = [oneValue(`${root}-1`), oneValue(`${root}-13`)]
    if (one === null || many === null || one.u !== many.u || one.n === 0) continue
    if (Math.abs(many.n - 13 * one.n) > 1e-9 || byUnit.get(one.u) !== props(`${root}-13`)) continue
    const step = written(one)
    if (step !== null) entry(root).step = step
  }
  for (const [root, e] of Object.entries(namedValues)) {
    // A multiple of the step (`h-4` is 4 × `0.25rem`) is found as one, so the
    // list need not have it. Not one the theme gives another value
    // (`--spacing-18: 4.75rem`): `h-18` is listed under that.
    const step = e.step === undefined ? null : quantity(e.step)
    const multiple = (name, value) => {
      const n = name.slice(root.length + 1)
      return step !== null && /^\d+(\.\d+)?$/.test(n) && written({ n: +n * step.n, u: step.u }) === value
    }
    const values = Object.entries(e.values)
      .map(([k, v]) => [k, v.filter((name) => !multiple(name, k)).sort()])
      .filter(([, v]) => v.length)
      .sort(([a], [b]) => a.localeCompare(b))
    e.values = Object.fromEntries(values)
  }
}

const manifest = {
  version: MANIFEST_VERSION,
  generator: 'tailwind-typed/generator/tw-manifest.mjs',
  tailwind: twVersion,
  bans: config.bans ?? {},
  data_types: DATA_TYPES,
  arb_samples: ARBITRARY_SAMPLES,
  prop_sets: propSets,
  classes,
  functional,
  // The modifier of an arbitrary property: `[color:red]/50`.
  property_modifier: modifierFacts('[color:red]'),
  variants,
  // name -> value; null when defined only on some element (value unknown)
  vars: Object.fromEntries([...Object.entries(vars), ...[...localVars].filter((v) => !(v in vars)).map((v) => [v, null])]
    .sort(([a], [b]) => a.localeCompare(b))),
  // The vars with a value that are given another one somewhere (under a
  // selector, in a media query, in a later rule): no one value holds everywhere.
  vars_overridden: [...overridden].sort((a, b) => a.localeCompare(b)),
  // patterns (trailing `*` = prefix) for vars set outside CSS, e.g. inline styles
  extra_vars: config.extra_vars ?? [],
  collisions,
  // class -> emission hazard that already exists (reported by the generator, not a tw! error)
  emission,
  // Legacy classes accepted in tw! literals (`"allow_legacy_classes": true`), when Tailwind doesn't know them.
  legacy_classes: config.allow_legacy_classes ? legacyClasses.filter((c) => classes[c] === undefined) : [],
  // The legacy classes Tailwind has too: a change to their rules changes the manifest.
  shared_classes: sharedClasses,
  // The config (relative to the manifest) and its fields the manifest is derived from (null when unset).
  config: { path: relToManifest(configPath), fields: Object.fromEntries(CONFIG_FIELDS.map((k) => [k, config[k] ?? null])) },
  // Project files this manifest is derived from (relative to the manifest, `/`-separated) → content hash.
  // The macro reports a stale manifest when one of them (or a config field above) changed.
  inputs: Object.fromEntries([...inputs].map((f) => [relToManifest(f), contentHash(fs.readFileSync(f))])
    .sort(([a], [b]) => (a < b ? -1 : a > b ? 1 : 0))),
  // Legacy stylesheets (relative to the manifest) → hash of what the manifest takes from them (section 5),
  // or `bytes:` and the hash of their content. Only `cargo tw` checks them.
  legacy,
  // root -> the value each of its named classes sets (section 6), and `step`:
  // what a bare number of it is a multiple of.
  canonical: Object.fromEntries(Object.entries(namedValues).sort(([a], [b]) => a.localeCompare(b))),
}
const out = stringify(manifest)
if (flags.has('--wrap')) await emit(JSON.stringify(collisions) + '\n')
if (flags.has('--check')) {
  const current = fs.existsSync(outPath) ? fs.readFileSync(outPath, 'utf8') : null
  if (current !== out) {
    const where = path.relative(process.cwd(), outPath)
    if (current === null) fail(`${where} does not exist; generate it with \`cargo tw manifest\``)
    fail(`${where} is stale: ${changes(current, manifest)}; regenerate it with \`cargo tw manifest\``)
  }
  console.log('tw-manifest is up to date')
} else {
  fs.writeFileSync(outPath, out)
  if (flags.has('--report')) {
    for (const [cls, msg] of Object.entries(emission)) console.log(`${cls}: ${msg} (e.g. ${emissionWhere[cls]})`)
  }
  console.log(`wrote ${outPath}: ${Object.keys(classes).length} classes, ${Object.keys(functional).length} functional roots, ` +
    `${variants.length} variants, ${Object.keys(vars).length} vars, ${Object.keys(collisions).length} legacy collisions, ` +
    `${Object.keys(emission).length} existing emission hazards (list them with --report), ` +
    `${(out.length / 1024).toFixed(0)} KiB`)
}

// What a regenerated manifest `next` changes in the manifest text `current`:
// its sections, with the entries that differ.
function changes(current, next) {
  let old
  try { old = JSON.parse(current) } catch { return 'it is not JSON' }
  const same = (a, b) => JSON.stringify(a) === JSON.stringify(b)
  const isMap = (v) => v && typeof v === 'object' && !Array.isArray(v)
  const sections = []
  for (const key of new Set([...Object.keys(next), ...Object.keys(old)])) {
    const [a, b] = [old[key], next[key]]
    if (same(a, b)) continue
    if (!isMap(a) || !isMap(b)) { sections.push(key); continue }
    const names = [...new Set([...Object.keys(a), ...Object.keys(b)])].filter((k) => !same(a[k], b[k]))
    sections.push(`${key} (${names.slice(0, 5).join(', ')}${names.length > 5 ? `, +${names.length - 5} more` : ''})`)
  }
  return sections.length ? `${sections.join(', ')} changed` : 'it is formatted differently'
}

// One entry per line in every top-level map and list, so a regenerated manifest diffs and merges line by line.
function relToManifest(file) {
  return path.relative(path.dirname(outPath), file).split(path.sep).join('/')
}

function stringify(m) {
  const entries = Object.entries(m).map(([k, v]) => {
    const key = JSON.stringify(k)
    if (Array.isArray(v) && v.length) return `${key}: [\n${v.map((x) => '  ' + JSON.stringify(x)).join(',\n')}\n]`
    if (v && typeof v === 'object' && Object.keys(v).length) {
      return `${key}: {\n${Object.entries(v).map(([k2, v2]) => `  ${JSON.stringify(k2)}: ${JSON.stringify(v2)}`).join(',\n')}\n}`
    }
    return `${key}: ${JSON.stringify(v)}`
  })
  return `{\n${entries.join(',\n')}\n}\n`
}

// Writes `s` and exits once it is flushed: a pipe on macOS is written
// asynchronously, and `process.exit` right after `write` truncates at 64 KiB.
async function emit(s) {
  await new Promise((resolve) => process.stdout.write(s, resolve))
  process.exit(0)
}
function fail(msg) { console.error(`error: ${msg}`); process.exit(1) }
