// legacy-facts.mjs reads a stylesheet as tailwind-typed-core's `legacy.rs`
// does: both are tested with the same cases (tests/legacy.rs there). Then the
// generator on a project with legacy stylesheets.
//
//   node legacy-facts.test.mjs        (with this directory's node_modules installed)

import assert from 'node:assert/strict'
import { spawnSync } from 'node:child_process'
import fs from 'node:fs'
import { createRequire } from 'node:module'
import os from 'node:os'
import path from 'node:path'
import { fileURLToPath } from 'node:url'
import { contentHash, legacyFacts } from './legacy-facts.mjs'

const cases = JSON.parse(fs.readFileSync(new URL('../../tailwind-typed-core/tests/fixture/legacy-facts.json', import.meta.url), 'utf8'))
const shared = (n) => n === 'flex' || n === 'p-2'
const candidate = (n) => shared(n) || n.startsWith('text-')
for (const { name, css, facts } of cases) {
  const found = legacyFacts(Buffer.from(css, 'utf8'), shared, candidate)
  assert.equal(found === null ? null : Buffer.from(found, 'latin1').toString('utf8'), facts, name)
}
// FNV-1a 32 test vector, and CRLF as LF (tailwind-typed-core `content_hash`).
assert.equal(contentHash(Buffer.from('a')), 'e40c292c')
assert.equal(contentHash('a\r\nb\n'), contentHash(Buffer.from('a\nb\n')))

// A project with two legacy stylesheets. The one in node_modules is not
// tracked, and has a class Tailwind has too (`container`).
{
  const version = JSON.parse(fs.readFileSync(createRequire(import.meta.url).resolve('tailwindcss/package.json'), 'utf8')).version
  const dir = fs.realpathSync(fs.mkdtempSync(path.join(os.tmpdir(), 'tw-legacy-')))
  const write = (file, content) => {
    fs.mkdirSync(path.dirname(path.join(dir, file)), { recursive: true })
    fs.writeFileSync(path.join(dir, file), content)
  }
  const generate = (...flags) => {
    const args = [fileURLToPath(new URL('tw-manifest.mjs', import.meta.url)), path.join(dir, 'tailwind-typed.json'), ...flags]
    const run = spawnSync(process.execPath, args, { cwd: dir, encoding: 'utf8' })
    return { ok: run.status === 0, output: run.stdout + run.stderr }
  }
  write('tailwind.css', '@import "tailwindcss";\n@source not "./tailwind-typed.json";\n@source not "./tw-manifest.json";\n')
  write('tailwind-typed.json', JSON.stringify({ tailwind_version: version, input: 'tailwind.css', legacy: ['legacy.css', 'node_modules/lib/lib.css'] }))
  write('src/main.rs', 'fn main() {}\n')
  write('node_modules/lib/lib.css', '.container { width: 90% }\n')
  write('legacy.css', ':root { --gap: 1px  2px }\n.card\n  .flex { margin: 0  auto }\n')
  const first = generate()
  assert.ok(first.ok, first.output)
  const manifest = JSON.parse(fs.readFileSync(path.join(dir, 'tw-manifest.json'), 'utf8'))
  assert.deepEqual(manifest.shared_classes, ['container', 'flex'])
  assert.deepEqual(Object.keys(manifest.legacy), ['legacy.css'], 'tracked by what the manifest takes from it')
  assert.ok(!('legacy.css' in manifest.inputs), 'and not by its bytes')

  // Written another way: the hash is the same, and so is the manifest's text.
  write('legacy.css', '/* built */\n:root { --gap: 1px 2px; }\n.card .flex { margin: 0 auto }\n/*# sourceMappingURL=legacy.css.map */\n')
  const same = generate('--check')
  assert.ok(same.ok, same.output)
  write('legacy.css', ':root { --gap: 1px 2px }\n.card .flex { margin: 1px auto }\n')
  const changed = generate('--check')
  assert.ok(!changed.ok && changed.output.includes('legacy (legacy.css)'), changed.output)

  // A stylesheet that isn't read as PostCSS reads it is in the manifest by
  // its bytes. It is still a legacy stylesheet, not an input: the macro
  // checks the inputs, and a legacy stylesheet may be a build output.
  const byBytes = (css) => {
    write('legacy.css', css)
    const run = generate()
    assert.ok(run.ok, run.output)
    const { legacy, inputs } = JSON.parse(fs.readFileSync(path.join(dir, 'tw-manifest.json'), 'utf8'))
    assert.deepEqual(legacy, { 'legacy.css': 'bytes:' + contentHash(Buffer.from(css)) })
    assert.deepEqual(Object.keys(inputs), ['tailwind.css'])
    // Any edit counts.
    write('legacy.css', css + '/* built */\n')
    const edited = generate('--check')
    assert.ok(!edited.ok && edited.output.includes('legacy (legacy.css)'), edited.output)
  }
  // No facts: an unquoted url() with a quote in it.
  byBytes(".card .flex { background: url(data:image/svg+xml;utf8,<svg xmlns='http://www.w3.org/2000/svg'/>) }\n")
  // A class Tailwind has too that the facts don't have: written with an escape.
  byBytes('.fl\\65x { display: flex }\n')
  fs.rmSync(dir, { recursive: true })
}
console.log(`ok: ${cases.length} cases`)
