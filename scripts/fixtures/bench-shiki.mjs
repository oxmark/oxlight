// Times Shiki's `codeToHtml` on one file, with the grammars and the
// `github-dark` theme of tests/fixtures (see docs/performance.md). With a
// third argument `dual`, it renders `github-light` and `github-dark` together.
//
// Usage: npm install && node bench-shiki.mjs <file> <language> [dual]
import { readdirSync, readFileSync } from 'node:fs'
import { createHighlighterCore } from 'shiki/core'
import { createOnigurumaEngine } from 'shiki/engine/oniguruma'

const fixtures = new URL('../../tests/fixtures/', import.meta.url).pathname
const langs = readdirSync(`${fixtures}langs`).map(f => JSON.parse(readFileSync(`${fixtures}langs/${f}`, 'utf8')))
const theme = JSON.parse(readFileSync(`${fixtures}themes/github-dark.json`, 'utf8'))
const light = JSON.parse(readFileSync(`${fixtures}themes/github-light.json`, 'utf8'))
const highlighter = await createHighlighterCore({ langs, themes: [theme, light], engine: createOnigurumaEngine(import('shiki/wasm')) })

const [path, lang, mode] = process.argv.slice(2)
const code = readFileSync(path, 'utf8')
const run = () => highlighter.codeToHtml(code, mode === 'dual'
  ? { lang, themes: { light: 'github-light', dark: 'github-dark' } }
  : { lang, theme: 'github-dark' }).length
for (let i = 0; i < 3; i++) run()
let best = Infinity
for (let i = 0; i < 15; i++) {
  const start = performance.now()
  run()
  best = Math.min(best, performance.now() - start)
}
console.log(`| Shiki 4.6 (Node, Oniguruma wasm) | ${best.toFixed(2)} ms | ${(Buffer.byteLength(code) / best / 1e3).toFixed(1)} MB/s |`)
