// Run npm ci in scripts/fixtures, then run node bundle-grammars.mjs /tmp/grammars.bin.
// For offline generation, point --upstream to the extracted tm-grammars package.
// Review the original grammar licenses before distributing the generated bundle.
import assert from 'node:assert/strict'
import { readFile, writeFile } from 'node:fs/promises'
import { resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import { parseArgs } from 'node:util'
import { deflateSync } from 'node:zlib'

// Shiki 4.8.2's exceptions to tm-grammars' embedded-language metadata.
// https://github.com/shikijs/shiki/blob/v4.8.2/packages/langs/scripts/langs.ts
const requiredEmbeds = new Map([
  ['asciidoc', []],
  ['latex', ['tex']],
  // Not in Shiki's list: these two add their fences to Markdown by injection, which
  // Shiki applies once they are loaded.
  ['markdown', ['nix', 'vue']],
  ['mdx', ['tsx']],
  ['wikitext', []],
])
const optionalEmbeds = new Map([
  ['astro', ['sass', 'scss', 'stylus', 'less']],
  // Breaks the cycle elixir -> elixir-heex -> heex -> elixir.
  ['elixir', ['elixir-heex']],
  ['haml', ['ruby', 'sass', 'coffee', 'markdown']],
  ['heex', ['sass', 'scss', 'less', 'stylus']],
  ['pug', ['sass', 'scss', 'stylus', 'coffee']],
  ['svelte', ['coffee', 'stylus', 'sass', 'scss', 'less', 'pug', 'markdown']],
  ['vue', ['markdown', 'pug', 'stylus', 'sass', 'scss', 'less', 'jsx', 'tsx', 'coffee',
    'jsonc', 'json5', 'yaml', 'toml', 'graphql']],
  ['vue-html', []],
])

const { positionals, values } = parseArgs({
  allowPositionals: true,
  options: {
    check: { type: 'boolean' },
    upstream: { type: 'string' },
  },
})
assert.equal(positionals.length, 1, 'Expected one output file path')
const [output] = positionals
const { packages: lock } = JSON.parse(
  await readFile(new URL('./package-lock.json', import.meta.url), 'utf8'),
)

const upstream = values.upstream
  ? pathToFileURL(`${resolve(values.upstream)}/`)
  : new URL('./node_modules/tm-grammars/', import.meta.url)
const manifest = JSON.parse(await readFile(new URL('package.json', upstream), 'utf8'))
assert.equal(manifest.name, 'tm-grammars')
assert.equal(manifest.version, lock['node_modules/tm-grammars'].version, 'Unexpected tm-grammars version')
const { grammars: publicGrammars, injections } = await import(new URL(manifest.exports['.'].import, upstream))

const registrations = new Map()
const scopes = new Set()
for (const info of [...publicGrammars, ...injections]) {
  const raw = JSON.parse(await readFile(new URL(`grammars/${info.name}.json`, upstream), 'utf8'))
  assert.equal(raw.name, info.name, 'Grammar name differs from catalog')
  assert.equal(raw.scopeName, info.scopeName, `Scope differs from catalog for ${info.name}`)
  assert(!scopes.has(raw.scopeName), `Conflicting scope ${raw.scopeName}`)
  assert(!registrations.has(raw.name), `Conflicting grammar ${raw.name}`)
  scopes.add(raw.scopeName)
  const registration = {
    ...raw,
    displayName: info.displayName,
    embeddedLangs: info.embedded,
    aliases: info.aliases,
  }
  const required = requiredEmbeds.get(raw.name)
  const optional = optionalEmbeds.get(raw.name)
  if (required) {
    registration.embeddedLangs = required
    registration.embeddedLangsLazy = (info.embedded ?? []).filter(name => !required.includes(name))
  } else if (optional) {
    registration.embeddedLangs = (info.embedded ?? []).filter(name => !optional.includes(name))
    registration.embeddedLangsLazy = optional
  }
  registrations.set(raw.name, registration)
}

function dependencyOrder(root) {
  const seen = new Set()
  const order = []
  function visit(name) {
    if (seen.has(name))
      return
    const registration = registrations.get(name)
    assert(registration, `Unknown dependency ${name} of ${root}`)
    seen.add(name)
    for (const dependency of registration.embeddedLangs ?? [])
      visit(dependency)
    order.push(name)
  }
  visit(root)
  return order
}

const publicNames = new Map()
const dependencies = new Map()
for (const { name, aliases = [] } of publicGrammars) {
  for (const key of [name, ...aliases]) {
    assert(!publicNames.has(key), `Conflicting public name ${key}`)
    assert(key === name || !registrations.has(key), `Alias ${key} conflicts with a grammar name`)
    publicNames.set(key, name)
  }
  dependencies.set(name, dependencyOrder(name))
}

const grammarNames = [...registrations.keys()].sort()
const indices = new Map(grammarNames.map((name, index) => [name, index]))
const compressed = []
let offset = 0
const grammars = grammarNames.map((name) => {
  const registration = registrations.get(name)
  const { scopeName: scope, injectTo: inject_to = [] } = registration
  assert(Array.isArray(inject_to) && inject_to.every((target) => typeof target === 'string'),
    `Invalid injection targets for ${name}`)
  const record = deflateSync(JSON.stringify(registration), { level: 9 })
  const start = offset
  offset += record.length
  compressed.push(record)
  return {
    name,
    scope,
    inject_to,
    start,
    end: offset,
    dependencies: (dependencies.get(name) ?? []).map((dependency) => indices.get(dependency)),
  }
})
const names = [...publicNames.keys()].sort().map((name) => [name, indices.get(publicNames.get(name))])
const header = Buffer.from(JSON.stringify({ grammars, names }))
const prefix = Buffer.alloc(4)
prefix.writeUInt32LE(header.length)
const bundle = Buffer.concat([prefix, header, ...compressed])

const notice = Buffer.concat([
  await readFile(new URL('LICENSE', upstream)),
  Buffer.from('\n'),
  await readFile(new URL('NOTICE', upstream)),
])

for (const [path, content] of [[output, bundle], [`${output}.NOTICE`, notice]]) {
  if (values.check) {
    assert(content.equals(await readFile(path)), `${path} differs from the generated file`)
  } else {
    await writeFile(path, content)
  }
}
console.log(`${grammars.length} grammars and ${names.length} names in ${output}`)
