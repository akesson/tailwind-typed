// What a manifest takes from a legacy stylesheet, as text: the manifest
// records a hash of it, so the stylesheet can change (a source map, comments
// and whitespace between rules, rules for classes Tailwind doesn't have)
// without making the manifest stale.
//
// `cargo tw` computes the same text: this file mirrors tailwind-typed-core's
// `legacy.rs` statement by statement (see there for the format), and
// `tests/fixture/legacy-facts.json` holds the cases both are tested with.
// Text is a string with one character per byte (latin1), so that it is cut
// and sorted by bytes, as in Rust.

const MAX_DEPTH = 64

const isSpace = (c) => c === ' ' || c === '\t' || c === '\n' || c === '\r' || c === '\f'

// The index after the string that starts at `i` (a quote); -1 if it doesn't end.
function stringEnd(t, i) {
  let j = i + 1
  while (j < t.length) {
    if (t[j] === '\\') j += 2
    else if (t[j] === t[i]) return j + 1
    else j += 1
  }
  return -1
}

// `css` without comments and with each run of whitespace as one space (none
// at the ends). Strings, unquoted `url(…)` and escaped characters stay as
// written. `null` if a string or `url(` doesn't end, or for an unquoted URL
// with a quote or `(` in it (PostCSS and `statements` would read it differently).
export function canonical(css) {
  const n = css.length
  const out = []
  let space = false
  const put = (from, to) => {
    if (space && out.length) out.push(' ')
    space = false
    out.push(css.slice(from, to))
  }
  let i = 0
  while (i < n) {
    const c = css[i]
    if (isSpace(c)) {
      space = true
      i += 1
    } else if (c === '/' && css[i + 1] === '*') {
      const end = css.indexOf('*/', i + 2)
      i = end < 0 ? n : end + 2
      space = true
    } else if (c === '"' || c === "'") {
      const end = stringEnd(css, i)
      if (end < 0) return null
      put(i, end)
      i = end
    } else if (c === '\\') {
      const end = Math.min(i + 2, n)
      put(i, end)
      i = end
    } else if (i + 4 <= n && css.slice(i, i + 4).toLowerCase() === 'url(') {
      let j = i + 4
      while (j < n && isSpace(css[j])) j += 1
      put(i, i + 4)
      if (j < n && (css[j] === '"' || css[j] === "'")) {
        // A quoted URL is a string: read next.
        i = j
      } else {
        let k = j
        while (k < n && css[k] !== ')') {
          if (css[k] === '"' || css[k] === "'" || css[k] === '(') return null
          k += css[k] === '\\' ? 2 : 1
        }
        if (k >= n) return null
        out.push(css.slice(j, k + 1))
        i = k + 1
      }
    } else {
      put(i, i + 1)
      i += 1
    }
  }
  return out.join('')
}

function trim(t, start, end) {
  while (start < end && t[start] === ' ') start += 1
  while (end > start && t[end - 1] === ' ') end -= 1
  return [start, end]
}

// The statements of canonical text from `i` to the end of the block (its `}`,
// or for `depth` 0 the end of the text), and where that is: `[statements, end]`.
// A statement is `…;` or `… { … }`: `{ start, end }` is the text before the
// `;` or `{` (trimmed), and a block has `open`, `close` and `inside`.
// `null` for text that isn't balanced.
function statements(t, i, depth) {
  if (depth > MAX_DEPTH) return null
  const n = t.length
  const out = []
  const simple = (from, to) => {
    const [start, end] = trim(t, from, to)
    if (start < end) out.push({ start, end })
  }
  for (;;) {
    const start = i
    let parens = 0
    while (i < n) {
      const c = t[i]
      if (c === '\\') { i += 2; continue }
      if (c === '"' || c === "'") {
        i = stringEnd(t, i)
        if (i < 0) return null
        continue
      }
      if (c === '(') parens += 1
      else if (c === ')') parens = Math.max(parens - 1, 0)
      else if (c === '{' && parens === 0 && t.startsWith('--', trim(t, start, i)[0])) {
        // `--x: { … } …`: the block is part of a custom property's value.
        const found = statements(t, i + 1, depth + 1)
        if (found === null) return null
        i = found[1] + 1
        continue
      } else if ((c === ';' || c === '{' || c === '}') && parens === 0) break
      i += 1
    }
    if (i >= n) {
      if (depth > 0 || parens > 0) return null
      simple(start, n)
      return [out, n]
    }
    if (t[i] === ';') {
      simple(start, i)
      i += 1
    } else if (t[i] === '{') {
      const found = statements(t, i + 1, depth + 1)
      if (found === null) return null
      const [inside, close] = found
      const [from, to] = trim(t, start, i)
      out.push({ start: from, end: to, open: i, close, inside })
      i = close + 1
    } else {
      if (depth === 0) return null
      simple(start, i)
      return [out, i]
    }
  }
}

const isName = (c) => /[A-Za-z0-9_-]/.test(c) || c.charCodeAt(0) >= 0x80

// The class names that a selector list puts on elements, as written (with
// their escapes): not those inside `:not(…)` or in a string.
function classNames(selectors) {
  const n = selectors.length
  const out = []
  let depth = 0 // open parentheses
  let not = 0 // the depth of the outermost open `:not(`; 0 outside one
  let i = 0
  while (i < n) {
    const c = selectors[i]
    if (c === '\\') {
      i += 2
    } else if (c === '"' || c === "'") {
      const end = stringEnd(selectors, i)
      i = end < 0 ? n : end
    } else if (c === '(') {
      depth += 1
      if (not === 0 && selectors.endsWith(':not', i)) not = depth
      i += 1
    } else if (c === ')') {
      if (not === depth) not = 0
      depth = Math.max(depth - 1, 0)
      i += 1
    } else if (c === '.') {
      let j = i + 1
      while (j < n && (selectors[j] === '\\' || isName(selectors[j]))) j += selectors[j] === '\\' ? 2 : 1
      j = Math.min(j, n)
      if (j > i + 1 && not === 0) out.push(selectors.slice(i + 1, j))
      i = Math.max(j, i + 1)
    } else {
      i += 1
    }
  }
  return out
}

// Whether `atRule` (as in a context) is `@keyframes`, with or without a vendor prefix.
const isKeyframes = (atRule) => /^@(-\w+-)?keyframes/.test(atRule)

// The custom properties that canonical text reads with `var(…)`.
function reads(t) {
  const out = new Set()
  let i = 0
  for (;;) {
    const at = t.indexOf('var(', i)
    if (at < 0) return out
    i = at + 4
    let j = i
    while (j < t.length && t[j] === ' ') j += 1
    if (!t.startsWith('--', j)) continue
    let k = j + 2
    while (k < t.length && /[A-Za-z0-9_-]/.test(t[k])) k += 1
    if (k > j + 2) out.add(t.slice(j, k))
  }
}

// Sorted by bytes (the text has one character per byte).
const sorted = (set) => [...set].sort((a, b) => (a < b ? -1 : a > b ? 1 : 0))

// What a manifest takes from the legacy stylesheet `css` (a Buffer), as text
// with one character per byte. `shared(name)` says whether a class is one
// Tailwind has too: its rules count in full. `candidate(name)` says whether a
// class could be one: its name counts, so a new such class is a change.
// `null` for a stylesheet that can't be read this way (an unclosed block or
// string): only its bytes can be compared.
export function legacyFacts(css, shared, candidate) {
  const t = canonical(css.toString('latin1'))
  if (t === null) return null
  const top = statements(t, 0, 0)
  if (top === null) return null
  const out = []
  const names = new Set()
  const record = (kind, context, text) => out.push(`${kind} ${context.map((c) => c + '|').join('')}${text}\n`)
  const walk = (list, context) => {
    for (const s of list) {
      const text = t.slice(s.start, s.end)
      if (s.inside === undefined) {
        if (text.startsWith('--')) record('var', context, text)
        continue
      }
      if (!text.startsWith('@') && !context.some(isKeyframes)) {
        let kept = false
        for (const name of classNames(text)) {
          // An escaped or non-ASCII name is not looked up: it counts.
          const plain = /^[\x00-\x7f]*$/.test(name) && !name.includes('\\')
          if (!plain || shared(name)) kept = true
          if (!plain || candidate(name)) names.add(name)
        }
        if (kept) {
          const [from, to] = trim(t, s.open + 1, s.close)
          record('rule', context, `${text}{${t.slice(from, to)}}`)
        }
      }
      context.push(text)
      walk(s.inside, context)
      context.pop()
    }
  }
  walk(top[0], [])
  for (const [kind, list] of [['reads', reads(t)], ['names', names]]) {
    out.push(kind + sorted(list).map((name) => ' ' + name).join('') + '\n')
  }
  return out.join('')
}

// FNV-1a (32 bit) of bytes (a Buffer, or text with one character per byte)
// with CRLF as LF, as hex: tailwind-typed-core's `content_hash`.
export function contentHash(bytes) {
  const at = typeof bytes === 'string' ? (i) => bytes.charCodeAt(i) : (i) => bytes[i]
  let h = 0x811c9dc5
  for (let i = 0; i < bytes.length; i++) {
    if (at(i) === 13 && at(i + 1) === 10) continue
    h = Math.imul(h ^ at(i), 0x01000193) >>> 0
  }
  return h.toString(16).padStart(8, '0')
}
