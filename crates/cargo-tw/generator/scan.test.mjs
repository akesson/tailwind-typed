// Tailwind reads every file under its sources for class names, the manifest
// and the config included. This builds real CSS, as the Tailwind CLI does, to
// check that the generator refuses a project whose build would read them, and
// that its fix works.
//
//   CARGO_TW=<the cargo-tw binary> node scan.test.mjs
//       (with this directory's node_modules installed; the generator asks
//       cargo-tw for the tw! literals of Rust sources)

import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import fs from 'node:fs'
import { createRequire } from 'node:module'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { Scanner } from '@tailwindcss/oxide'
import { compile } from 'tailwindcss'

// The generator runs in each test project's directory.
if (process.env.CARGO_TW) process.env.CARGO_TW = path.resolve(process.env.CARGO_TW)

const require = createRequire(import.meta.url)
const generator = fileURLToPath(new URL('tw-manifest.mjs', import.meta.url))
const version = JSON.parse(fs.readFileSync(require.resolve('tailwindcss/package.json'), 'utf8')).version

// A project: `files` are path -> content. Its config pins the installed Tailwind.
function project(files) {
  const dir = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'tw-scan-')))
  for (const [file, content] of Object.entries(files)) {
    fs.mkdirSync(path.dirname(path.join(dir, file)), { recursive: true })
    fs.writeFileSync(path.join(dir, file), content)
  }
  return dir
}
const config = (more = {}) => JSON.stringify({ tailwind_version: version, input: 'tailwind.css', ...more })

function generate(dir, ...flags) {
  const run = spawnSync(process.execPath, [generator, path.join(dir, 'tailwind-typed.json'), ...flags], { cwd: dir, encoding: 'utf8' })
  return { ok: run.status === 0, output: run.stdout + run.stderr }
}

// `--wrap`: the collisions once the class strings at `ranges` (file -> [[start, end]]) are wrapped in tw!.
function wrap(dir, ranges) {
  const run = spawnSync(process.execPath, [generator, path.join(dir, 'tailwind-typed.json'), '--wrap'],
    { cwd: dir, encoding: 'utf8', input: JSON.stringify(ranges) })
  assert.equal(run.status, 0, run.stderr)
  return JSON.parse(run.stdout)
}

// The CSS the Tailwind CLI builds when run in `cwd`.
async function build(cwd, input = path.join(cwd, 'tailwind.css')) {
  const compiled = await compile(fs.readFileSync(input, 'utf8'), {
    base: path.dirname(input),
    async loadStylesheet(id, base) {
      const file = id === 'tailwindcss' ? require.resolve('tailwindcss/index.css') : path.resolve(base, id)
      return { path: file, content: fs.readFileSync(file, 'utf8'), base: path.dirname(file) }
    },
  })
  const sources = [...compiled.sources]
  if (compiled.root === null) sources.push({ base: cwd, pattern: '**/*', negated: false })
  else if (compiled.root !== 'none') sources.push({ ...compiled.root, negated: false })
  return compiled.build(new Scanner({ sources }).scan())
}

const NOT = '@source not "./tailwind-typed.json";\n@source not "./tw-manifest.json";\n'
const SOURCE = 'fn main() { let _ = "flex p-4"; }\n'

// 1. The default layout: everything next to the stylesheet.
{
  const dir = project({ 'tailwind.css': '@import "tailwindcss";\n', 'tailwind-typed.json': config(), 'src/main.rs': SOURCE })
  const refused = generate(dir)
  assert.ok(!refused.ok, 'a scanned manifest must be refused')
  for (const line of NOT.trim().split('\n')) assert.ok(refused.output.includes(line), `the error names the fix: ${refused.output}`)
  assert.ok(!fs.existsSync(path.join(dir, 'tw-manifest.json')), 'nothing is written')

  // The fix the error printed.
  fs.appendFileSync(path.join(dir, 'tailwind.css'), NOT)
  assert.ok(generate(dir).ok, 'generates with the files excluded')
  assert.ok(generate(dir, '--check').ok, 'the manifest it wrote is up to date')
  const css = await build(dir)
  assert.ok(css.includes('.p-4'), 'the build has the classes of the sources')
  assert.ok(!css.includes('.animate-bounce'), 'and none that only the manifest names')
  assert.ok(css.length < 100_000, `${css.length} bytes of CSS`)

  // What the check is for: without the fix, the build reads the manifest.
  fs.writeFileSync(path.join(dir, 'tailwind.css'), '@import "tailwindcss";\n')
  assert.ok((await build(dir)).includes('.animate-bounce'), 'Tailwind reads tw-manifest.json')
  assert.ok(!generate(dir, '--check').ok, '`--check` refuses it too')
  fs.rmSync(dir, { recursive: true })
}

// 2. A config names classes too (bans, allowed collisions).
{
  const dir = project({
    'tailwind.css': '@import "tailwindcss";\n@source not "./tw-manifest.json";\n',
    'tailwind-typed.json': config({ bans: { utilities: { 'font-bold': 'no bold' } } }),
    'src/main.rs': SOURCE,
  })
  assert.ok((await build(dir)).includes('.font-bold'), 'Tailwind reads tailwind-typed.json')
  const refused = generate(dir)
  assert.ok(!refused.ok && refused.output.includes('@source not "./tailwind-typed.json";'), refused.output)
  fs.rmSync(dir, { recursive: true })
}

// 3. Apps that scan a directory above them read each other's files: one
//    pattern per file name covers them all.
{
  const css = (more = '') => `@import "tailwindcss" source(none);\n@source "../..";\n${more}`
  const dir = project({
    'apps/a/tailwind.css': css(),
    'apps/a/tailwind-typed.json': config(),
    'apps/b/tailwind.css': css(),
    'apps/b/tailwind-typed.json': config(),
    'apps/b/tw-manifest.json': '{"classes":{"animate-bounce":1}}',
    'ui/src/lib.rs': SOURCE,
  })
  const a = path.join(dir, 'apps/a')
  const refused = generate(a)
  const fix = '@source not "../**/tailwind-typed.json";\n@source not "../**/tw-manifest.json";\n'
  assert.ok(!refused.ok, 'another app\'s manifest is scanned too')
  for (const line of fix.trim().split('\n')) assert.ok(refused.output.includes(line), refused.output)
  fs.writeFileSync(path.join(a, 'tailwind.css'), css(fix))
  assert.ok(generate(a).ok && generate(a, '--check').ok, 'generates with the pattern')
  const built = await build(a)
  assert.ok(built.includes('.p-4') && !built.includes('.animate-bounce'), 'the build reads the sources only')
  fs.rmSync(dir, { recursive: true })
}

// 4. Sources that don't cover the files need nothing.
{
  const dir = project({
    'tailwind.css': '@import "tailwindcss" source(none);\n@source "./src";\n',
    'tailwind-typed.json': config(),
    'src/main.rs': SOURCE,
  })
  assert.ok(generate(dir).ok && generate(dir, '--check').ok)
  fs.rmSync(dir, { recursive: true })
}

// 5. `cargo tw migrate` asks what wrapping plain class strings changes: a
//    plain string is a spelling that makes Tailwind emit the class, a wrapped
//    one is a use, so the last plain spelling of a hazard class must stay.
{
  const source = 'rsx! { div { class: "é left-6" } div { class: "top-2" } div { class: "top-2 x" } }\n'
  const dir = project({
    'tailwind.css': '@import "tailwindcss" source(none);\n@source "./src";\n',
    'tailwind-typed.json': config({ legacy: ['legacy.css'] }),
    'legacy.css': '.badge.left-6 { color: red; }\n.badge.top-2 { color: blue; }\n',
    'src/main.rs': source,
  })
  assert.ok(generate(dir).ok)
  const file = path.join(dir, 'src/main.rs')
  // Byte ranges, as cargo-tw sends them (`é` is two bytes).
  const range = (text) => { const at = Buffer.from(source).indexOf(text); return [at, at + Buffer.byteLength(text)] }
  assert.deepEqual(wrap(dir, {}), {}, 'both classes are spelled by plain strings')
  const wrapped = wrap(dir, { [file]: [range('"é left-6"'), range('"top-2"')] })
  assert.deepEqual(Object.keys(wrapped), ['left-6'], 'left-6 loses its only spelling; top-2 keeps one')
  assert.ok(generate(dir, '--check').ok, 'the query writes nothing')
  fs.rmSync(dir, { recursive: true })
}

// 6. What is inside a tw! literal is a use, not a spelling, and cargo-tw's
//    lexer says what is inside one: a `tw!` in a comment or in a string is
//    text that Tailwind reads, a string in a branch of a `tw_fmt!` argument is
//    a use (the macro checks it), one in its condition is not.
{
  const dir = project({
    'tailwind.css': '@import "tailwindcss" source(none);\n@source "./src";\n',
    'tailwind-typed.json': config({ legacy: ['legacy.css'] }),
    'legacy.css': ['left-6', 'top-2', 'right-4', 'bottom-8', 'inset-3', 'z-10'].map((c) => `.badge.${c} { color: red; }\n`).join(''),
    'src/main.rs': [
      '// é tw!("left-6")',
      'const S: &str = "tw!(\\"bottom-8\\")";',
      'const A: Tw = tw /* é */ ! (/* é */ "top-2");',
      'fn f(a: &str) -> TwString { tw_fmt!("{}", if a == "inset-3" { "right-4" } else { "" }) }',
      '#[derive(TwVariant)] enum E { #[tw("z-10")] A }',
    ].join('\n') + '\n',
  })
  const result = generate(dir)
  assert.ok(result.ok, result.output)
  const manifest = JSON.parse(fs.readFileSync(path.join(dir, 'tw-manifest.json'), 'utf8'))
  assert.deepEqual(Object.keys(manifest.emission).sort(), ['bottom-8', 'inset-3', 'left-6'], 'spelled outside tw! literals')
  assert.deepEqual(Object.keys(manifest.collisions).sort(), ['right-4', 'top-2', 'z-10'], 'only in tw! literals')

  // Run with node alone, the generator stops at what looks like a literal,
  // and not at a `tw` that is something else.
  const alone = (source) => {
    fs.writeFileSync(path.join(dir, 'src/main.rs'), source)
    const run = spawnSync(process.execPath, [generator, path.join(dir, 'tailwind-typed.json'), '--check'],
      { cwd: dir, encoding: 'utf8', env: { ...process.env, CARGO_TW: '' } })
    return run.stdout + run.stderr
  }
  assert.match(alone('const A: Tw = tw /* c */ !("top-2");\n'), /seem to have tw! literals \(src\/main\.rs\)/)
  assert.doesNotMatch(alone('fn f(a: &P, b: &P) -> bool { a.tw != b.tw }\n'), /tw! literals/)
  fs.rmSync(dir, { recursive: true })
}

console.log(`scan.test.mjs: ok (Tailwind ${version})`)
