// Generates tests/fixtures/transformers.json: the output of `codeToHtml` with
// the line transformers of `@shikijs/transformers` that oxlight ports.
//
// Usage: npm install && node transformers.mjs

import { readdir, readFile, writeFile } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import {
  transformerMetaHighlight,
  transformerNotationDiff,
  transformerNotationErrorLevel,
  transformerNotationFocus,
  transformerNotationHighlight,
} from '@shikijs/transformers'
import { createHighlighterCore } from 'shiki/core'
import { createOnigurumaEngine } from 'shiki/engine/oniguruma'

const root = join(dirname(fileURLToPath(import.meta.url)), '..', '..')
const fixtures = join(root, 'tests', 'fixtures')

const langs = []
for (const file of (await readdir(join(fixtures, 'langs'))).sort())
  langs.push(JSON.parse(await readFile(join(fixtures, 'langs', file), 'utf8')))
const themes = []
for (const name of ['github-dark', 'github-light'])
  themes.push(JSON.parse(await readFile(join(fixtures, 'themes', `${name}.json`), 'utf8')))

const highlighter = await createHighlighterCore({
  langs,
  themes,
  engine: createOnigurumaEngine(import('shiki/wasm')),
})

const FACTORIES = {
  'notation-diff': transformerNotationDiff,
  'notation-highlight': transformerNotationHighlight,
  'notation-focus': transformerNotationFocus,
  'notation-error-level': transformerNotationErrorLevel,
  'meta-highlight': transformerMetaHighlight,
}
const ALL = ['notation-diff', 'notation-highlight', 'notation-focus', 'notation-error-level']

const TS = `const a = 1 // [!code ++]
const b = 2 // [!code --]
// [!code highlight]
const c = 3
const d = 4 // [!code focus]
const e = 5 // [!code error]
const f = 6 // [!code warning]
const g = 7 // [!code info]
const h = 8 // [!code hl]
console.log(a) // [!code highlight:3]
console.log(b)
console.log(c)
console.log(d) // keep this comment [!code ++]
console.log(e) /* [!code --] */
console.log(f) // [!code ++] [!code focus]
console.log(g) // [!CODE HIGHLIGHT]
console.log(h) // [!code unknown]
  // [!code focus:2]
  indented()
  more()
// [!code ++]`

const cases = [
  { name: 'ts-all', lang: 'typescript', transformers: ALL, code: TS },
  { name: 'ts-diff-only', lang: 'typescript', transformers: ['notation-diff'], code: TS },
  { name: 'ts-highlight-only', lang: 'typescript', transformers: ['notation-highlight'], code: TS },
  { name: 'ts-focus-then-diff', lang: 'typescript', transformers: ['notation-focus', 'notation-diff'], code: TS },
  { name: 'ts-dual', lang: 'typescript', transformers: ALL, code: TS, dual: true },
  { name: 'js-meta', lang: 'javascript', transformers: ['meta-highlight', ...ALL], meta: '{1,3-4}', code: TS },
  { name: 'js-meta-only', lang: 'javascript', transformers: ['meta-highlight'], meta: 'title="a.js" {2}', code: 'let x = 1\nlet y = 2\nlet z = 3' },
  { name: 'js-meta-none', lang: 'javascript', transformers: ['meta-highlight'], meta: 'title="a.js"', code: 'let x = 1\nlet y = 2' },
  {
    name: 'rust',
    lang: 'rust',
    transformers: ALL,
    code: `fn main() {
    let a = 1; // [!code ++]
    let b = 2; // [!code --]
    // [!code highlight:2]
    println!("{a}");
    println!("{b}");
    /* [!code focus] */
    let c = a + b; /* [!code error] */
}
// [!code --]
`,
  },
  {
    name: 'python',
    lang: 'python',
    transformers: ALL,
    code: `def f(): # [!code ++]
    return 1 # [!code --]
# [!code highlight]
x = f()
print(x)  # comment [!code focus]
`,
  },
  {
    name: 'shell',
    lang: 'shellscript',
    transformers: ALL,
    code: `echo a # [!code ++]
echo b # [!code --]
  # [!code warning]
ls -la`,
  },
  {
    name: 'css',
    lang: 'css',
    transformers: ALL,
    code: `a { color: red; } /* [!code ++] */
b { color: blue; } /* [!code --] */
/* [!code highlight] */
c { color: green; }`,
  },
  {
    name: 'html',
    lang: 'html',
    transformers: ALL,
    code: `<div> <!-- [!code ++] -->
  <p>Hi</p> <!-- [!code --] -->
<!-- [!code focus] -->
</div>`,
  },
  {
    name: 'php',
    lang: 'php',
    transformers: ALL,
    code: `<?php
$a = 1; // [!code ++]
$b = 2; # [!code --]
// [!code highlight]
echo $a;`,
  },
  {
    name: 'sql',
    lang: 'sql',
    transformers: ALL,
    code: `SELECT 1; -- [!code ++]
SELECT 2; -- [!code --]
-- [!code highlight]
SELECT 3;`,
  },
  {
    name: 'no-notation',
    lang: 'typescript',
    transformers: ALL,
    code: `const a = 1 // plain comment
const url = "http://example.com" // [!code ++]
const s = "// not a comment"
/** doc [!code focus] */
let x = 1 // a // b`,
  },
  {
    name: 'range-past-end',
    lang: 'typescript',
    transformers: ['notation-highlight'],
    code: 'a() // [!code highlight:10]\nb()',
  },
  {
    name: 'only-notation',
    lang: 'typescript',
    transformers: ['notation-diff'],
    code: '// [!code ++]',
  },
  {
    name: 'empty-lines',
    lang: 'typescript',
    transformers: ALL,
    code: '\n// [!code ++]\n\nx()\n\n// [!code --]\n',
  },
  {
    name: 'plaintext',
    lang: 'text',
    transformers: ALL,
    code: 'hello // [!code ++]\n// [!code focus]\nworld',
  },
  {
    name: 'json',
    lang: 'json',
    transformers: ALL,
    code: '{\n  "a": 1, // [!code ++]\n  "b": 2 // [!code --]\n}',
  },
]

const out = []
for (const c of cases) {
  const options = {
    lang: c.lang,
    transformers: c.transformers.map(t => FACTORIES[t]()),
  }
  if (c.dual) options.themes = { light: 'github-light', dark: 'github-dark' }
  else options.theme = 'github-dark'
  if (c.meta !== undefined) options.meta = { __raw: c.meta }
  const html = highlighter.codeToHtml(c.code, options)
  out.push({
    name: c.name,
    lang: c.lang,
    dual: !!c.dual,
    meta: c.meta ?? null,
    transformers: c.transformers,
    code: c.code,
    html,
  })
}
await writeFile(join(fixtures, 'transformers.json'), `${JSON.stringify(out, null, 1)}\n`)
