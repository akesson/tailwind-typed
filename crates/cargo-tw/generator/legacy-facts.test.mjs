// legacy-facts.mjs reads a stylesheet as tailwind-typed-core's `legacy.rs`
// does: both are tested with the same cases (tests/legacy.rs there).
//
//   node legacy-facts.test.mjs

import assert from 'node:assert/strict'
import fs from 'node:fs'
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
console.log(`ok: ${cases.length} cases`)
