// Generates tests/fixtures/transformers.json: the output of `codeToHtml` with
// the transformers of `@shikijs/transformers` that oxlight ports.
//
// Usage: npm install && node transformers.mjs

import { readdir, readFile, writeFile } from 'node:fs/promises'
import { dirname, join } from 'node:path'
import { fileURLToPath } from 'node:url'
import {
  transformerMetaHighlight,
  transformerMetaWordHighlight,
  transformerNotationDiff,
  transformerNotationErrorLevel,
  transformerNotationFocus,
  transformerNotationHighlight,
  transformerNotationWordHighlight,
  transformerRemoveComments,
  transformerRemoveLineBreak,
  transformerRemoveNotationEscape,
  transformerRenderIndentGuides,
  transformerRenderLineNumber,
  transformerRenderWhitespace,
  transformerStyleToClass,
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
  'notation-highlight-word': transformerNotationWordHighlight,
  'meta-word-highlight': transformerMetaWordHighlight,
  'remove-comments': transformerRemoveComments,
  'remove-line-break': transformerRemoveLineBreak,
  'remove-notation-escape': transformerRemoveNotationEscape,
  'render-indent-guides': transformerRenderIndentGuides,
  'render-line-number': transformerRenderLineNumber,
  'render-whitespace': transformerRenderWhitespace,
  'style-to-class': transformerStyleToClass,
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

const WORDS = `const value = 1 // [!code word:value]
console.log(value, value)
const other = value + 2
// [!code word:log:1]
console.log(other)
console.log(other) // [!code word:other]
let x = "\\[x\\]" // [!code word:\\:x]
let émoji = '🦀 crab 🦀' // [!code word:crab]`

const INDENTED = `function f() {
  if (a) {
\treturn 1
      // deep
  }

    odd()
}
   `

const NEW_CASES = [
  { name: 'word-notation', lang: 'typescript', transformers: ['notation-highlight-word'], code: WORDS },
  { name: 'word-notation-and-diff', lang: 'typescript', transformers: ['notation-diff', 'notation-highlight-word', 'notation-highlight'], code: WORDS + '\n// [!code ++]\nlast()' },
  { name: 'word-notation-dual', lang: 'typescript', transformers: ['notation-highlight-word'], code: WORDS, dual: true },
  { name: 'meta-word', lang: 'typescript', transformers: ['meta-word-highlight'], meta: '/value/ /log/ /\\/x/', code: 'const value = 1\nconsole.log(value, valuevalue)\nconst x = "a/x" // value' },
  { name: 'meta-word-spanning', lang: 'typescript', transformers: ['meta-word-highlight'], meta: '/= 1/ /const value = 1/ /e(v/', code: 'const value = 1\nconsole.log(value, value)\nf(v)' },
  { name: 'meta-word-whole-line', lang: 'typescript', transformers: ['meta-word-highlight', 'meta-highlight'], meta: '{2} /value/ /const a/', code: 'value\nconst a\nconst ab' },
  { name: 'meta-word-none', lang: 'typescript', transformers: ['meta-word-highlight'], meta: 'title="x"', code: 'const value = 1' },
  { name: 'meta-word-unicode', lang: 'typescript', transformers: ['meta-word-highlight'], meta: '/crab/ /é/', code: "let émoji = '🦀 crab 🦀'\nlet é = 'crab'" },
  { name: 'remove-comments', lang: 'typescript', transformers: ['remove-comments'], code: `// leading comment
const a = 1 // trailing
/* block */ const b = 2
/**
 * doc
 */
function f() {
  return a /* inline */ + b
}
const s = "// not a comment"` },
  { name: 'remove-comments-dual', lang: 'typescript', transformers: ['remove-comments'], dual: true, code: 'const a = 1 // trailing\n// gone\nlet b = 2' },
  { name: 'remove-comments-python', lang: 'python', transformers: ['remove-comments', 'notation-diff'], code: '# comment\nx = 1  # [!code ++]\ny = 2' },
  { name: 'remove-line-break', lang: 'typescript', transformers: ['remove-line-break'], code: 'const a = 1\n\nconst b = 2\n' },
  { name: 'remove-line-break-diff', lang: 'typescript', transformers: ['remove-line-break', 'notation-diff'], code: 'const a = 1 // [!code ++]\n// [!code --]\nconst b = 2' },
  { name: 'remove-notation-escape', lang: 'typescript', transformers: ['notation-diff', 'remove-notation-escape'], code: 'const a = 1 // [\\!code ++]\nconst b = 2 // [!code ++]\nconst c = "[\\!code --] [\\!code --]"' },
  { name: 'indent-guides', lang: 'typescript', transformers: ['render-indent-guides'], code: INDENTED },
  { name: 'indent-guides-meta-4', lang: 'typescript', transformers: ['render-indent-guides'], meta: '{indent:4}', code: INDENTED },
  { name: 'indent-guides-meta-false', lang: 'typescript', transformers: ['render-indent-guides'], meta: '{indent:false}', code: INDENTED },
  { name: 'indent-guides-python', lang: 'python', transformers: ['render-indent-guides', 'notation-diff'], code: 'def f():\n    if x:\n        return 1 # [!code ++]\n\n    return 2' },
  { name: 'line-number', lang: 'typescript', transformers: ['render-line-number'], code: 'const a = 1\n\nconst b = 2\n' },
  { name: 'line-number-diff', lang: 'typescript', transformers: ['notation-diff', 'render-line-number'], code: 'const a = 1\n// [!code --]\nconst b = 2' },
  { name: 'whitespace', lang: 'typescript', transformers: ['render-whitespace'], code: INDENTED + '\nlet  a =\t"x  y" ;  ' },
  { name: 'whitespace-dual', lang: 'typescript', transformers: ['render-whitespace'], dual: true, code: '  let  a = 1\t' },
  { name: 'whitespace-indent-guides', lang: 'typescript', transformers: ['render-indent-guides', 'render-whitespace'], code: INDENTED },
  { name: 'style-to-class', lang: 'typescript', transformers: ['style-to-class'], code: 'const a = 1 // comment\nlet b = "x"' },
  { name: 'style-to-class-dual', lang: 'typescript', transformers: ['style-to-class', 'notation-diff'], dual: true, code: 'const a = 1 // [!code ++]\nlet b = "x"' },
  { name: 'style-to-class-whitespace', lang: 'typescript', transformers: ['render-whitespace', 'style-to-class'], code: '  let  a = 1' },
  { name: 'style-to-class-plain', lang: 'text', transformers: ['style-to-class', 'render-line-number'], code: 'plain\ntext' },
  { name: 'everything', lang: 'typescript', transformers: ['notation-diff', 'notation-highlight', 'notation-focus', 'notation-error-level', 'notation-highlight-word', 'meta-highlight', 'remove-notation-escape', 'render-indent-guides', 'render-whitespace', 'style-to-class'], meta: '{1}', code: INDENTED + '\n  const word = 1 // [!code word:word]\n  word // [!code ++]\n// [\\!code focus]' },
  { name: 'everything-ordered', lang: 'typescript', transformers: ['notation-diff', 'notation-highlight', 'notation-focus', 'notation-error-level', 'notation-highlight-word', 'meta-highlight', 'meta-word-highlight', 'remove-notation-escape', 'render-line-number', 'render-indent-guides', 'style-to-class'], meta: '{1} /odd/', code: INDENTED.replace('\n\n', '\n  x\n') + '\n  const word = 1 // [!code word:word]\n  word // [!code error]\n// [\\!code focus]' },
  { name: 'style-to-class-word', lang: 'typescript', transformers: ['style-to-class', 'notation-highlight-word'], code: 'const value = 1 // [!code word:alu]\nvalue' },
  { name: 'style-to-class-word-dual', lang: 'typescript', transformers: ['style-to-class', 'notation-highlight-word'], dual: true, code: 'const value = 1 // [!code word:alu]\nvalue' },
  { name: 'whitespace-word', lang: 'typescript', transformers: ['notation-highlight-word', 'render-whitespace'], code: 'let a = "x y z" // [!code word:y z]\nlet b = " y z"' },
  { name: 'whitespace-meta-word', lang: 'typescript', transformers: ['meta-word-highlight', 'render-whitespace'], meta: '/= 1/', code: 'const a = 1\nlet b = 1' },
  { name: 'line-number-meta-word', lang: 'typescript', transformers: ['render-line-number', 'meta-word-highlight'], meta: '/const/', code: 'const a = 1\nx' },
  { name: 'remove-comments-meta', lang: 'typescript', transformers: ['remove-comments', 'meta-highlight', 'render-line-number'], meta: '{2}', code: '// one\nconst a = 1\nconst b = 2' },
  { name: 'word-count-zero', lang: 'typescript', transformers: ['notation-highlight-word'], code: '// [!code word:a:0]\na\na' },
  { name: 'meta-word-repeated', lang: 'typescript', transformers: ['meta-word-highlight'], meta: '/aa/ /aa/', code: 'aaaa aa' },
  { name: 'meta-word-overlap', lang: 'typescript', transformers: ['meta-word-highlight'], meta: '/ab/ /bc/', code: 'abc' },
  { name: 'indent-guides-tabs', lang: 'python', transformers: ['render-indent-guides'], meta: '{indent:4}', code: 'if x:\n\tif y:\n\t\tz()\n  \t w()\n' },
  { name: 'word-notation-astral', lang: 'typescript', transformers: ['notation-highlight-word'], code: "// [!code word:🦀]\nconst c = '🦀 🦀🦀x🦀'" },
  { name: 'word-notation-overlapping', lang: 'typescript', transformers: ['notation-highlight-word'], code: '// [!code word:aba]\nconst s = "ababa aba" + ababa' },
  { name: 'word-notation-many', lang: 'typescript', transformers: ['notation-highlight-word'], code: '// [!code word:a:3]\n' + 'a+a*a+'.repeat(20) + '\nconst a = [a, a]\na' },
  { name: 'meta-word-astral', lang: 'typescript', transformers: ['meta-word-highlight'], meta: '/🦀/', code: "const c = '🦀 🦀🦀x🦀'\n// 🦀" },
  { name: 'meta-word-many', lang: 'typescript', transformers: ['meta-word-highlight'], meta: '/a/ /bb/', code: 'aaa bb a\nconst a = [a, "abba", bbb]\na' },
  { name: 'meta-word-after-line-removed', lang: 'typescript', transformers: ['notation-diff', 'meta-word-highlight'], meta: '/a/', code: 'const a = 1\n// [!code ++]\nb()' },
]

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
  ...NEW_CASES,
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
  if (c.transformers.includes('remove-comments')) options.includeExplanation = 'scopeName'
  let html = null
  let error = null
  try {
    html = highlighter.codeToHtml(c.code, options)
  }
  catch (e) {
    error = String(e.message)
  }
  const styleToClass = options.transformers.find(t => t.getCSS)
  out.push({
    name: c.name,
    lang: c.lang,
    dual: !!c.dual,
    meta: c.meta ?? null,
    transformers: c.transformers,
    code: c.code,
    html,
    error,
    css: styleToClass ? styleToClass.getCSS() : null,
  })
}
await writeFile(join(fixtures, 'transformers.json'), `${JSON.stringify(out, null, 1)}\n`)
