<h1>
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="https://raw.githubusercontent.com/oxmark/oxlight/main/.github/assets/banner-dark.png">
    <img alt="oxlight" src="https://raw.githubusercontent.com/oxmark/oxlight/main/.github/assets/banner-light.png" width="100%">
  </picture>
</h1>

Syntax highlighting with TextMate grammars and VS Code themes, in Rust.

**Documentation:** [oxmark.cigalis.fr](https://oxmark.cigalis.fr/rust/oxlight), with a [migration guide from Shiki](https://oxmark.cigalis.fr/migrate/shiki). API reference on [docs.rs](https://docs.rs/oxlight).

oxlight is a port of [Shiki](https://shiki.style). It reads the same language
and theme JSON files as Shiki, and produces the same HTML, byte for byte.
It is the highlighting core of Oxmark, a Rust port
of Comark, and is built for speed. Bindings for other languages live in
separate projects.

```rust
use oxlight::{HighlightOptions, Highlighter};

let mut highlighter = Highlighter::new();
highlighter.load_language_json(&std::fs::read_to_string("rust.json")?)?;
highlighter.load_theme_json(&std::fs::read_to_string("github-dark.json")?)?;

let html = highlighter.code_to_html(
    "fn main() {}",
    &HighlightOptions::new("rust", "github-dark"),
)?;
// <pre class="shiki github-dark" style="background-color:#24292e;color:#e1e4e8" tabindex="0"><code>...
```

## Features

- **TextMate grammars**: a port of
  [vscode-textmate](https://github.com/microsoft/vscode-textmate) (begin/end
  and begin/while rules, captures, back references, `\A`/`\G` anchors,
  embedded grammars, injections), running on
  [ferroni](https://crates.io/crates/ferroni), a pure Rust port of
  [Oniguruma](https://github.com/kkos/oniguruma), the regex engine the
  grammars are written for. Each rule's patterns are searched together by
  ferroni's multi-pattern scanner. No C compiler or system library is needed,
  and the crate builds for WebAssembly as is.
- **VS Code themes**: scope selectors with parent scopes, font styles, and
  Shiki's normalization (default colors, non-hex colors such as CSS variables,
  color replacements).
- **Shiki compatible output**: `code_to_html` and `code_to_tokens`, including
  multiple themes (light/dark) with CSS variables or `light-dark()`,
  whitespace merging and merging of same-style tokens.
- **Shareable**: a `Highlighter` is `Send + Sync`, compiles each grammar once,
  lazily, and caches compiled regexes.

## Languages and themes

Supply grammars and themes as JSON in the format of Shiki's registrations. Sources include:

- [`tm-grammars`](https://github.com/shikijs/textmate-grammars-themes) and
  [`tm-themes`](https://github.com/shikijs/textmate-grammars-themes), or the
  `@shikijs/langs` and `@shikijs/themes` npm packages;
- any VS Code theme (`tokenColors` and `colors`) or TextMate grammar in JSON.

A language that embeds others (for example PHP, which embeds HTML, CSS,
JavaScript and SQL) needs those languages to be loaded too.

Run the example CLI from the repository root using the checked-in fixtures.
The `md` alias selects Markdown, and the JavaScript and Rust grammars highlight
the sample's fenced code blocks.

```sh
cargo run --example highlight -- \
  tests/fixtures/langs/markdown.json \
  tests/fixtures/langs/javascript.json \
  tests/fixtures/langs/rust.json \
  tests/fixtures/themes/github-dark.json \
  md tests/fixtures/samples/readme.markdown.txt
```

In Rust, load all three grammars with `load_language_json` on the same
`Highlighter` and select the alias with `HighlightOptions::new("md", "github-dark")`.

### Embedding Shiki grammars in a binary

Enable Oxlight's `bundled-grammars` Cargo feature. From an Oxlight source checkout,
generate a pack directly from `tm-grammars` 1.34.1 using Shiki 4.8.2's rules
for language IDs, aliases and dependencies:

```sh
cd scripts/fixtures
npm ci
node bundle-grammars.mjs /path/to/app/src/shiki-grammars.bin
```

In your application's Rust code, embed the pack and load a theme as usual:

```rust
let mut highlighter =
    oxlight::Highlighter::with_bundled_grammars(include_bytes!("shiki-grammars.bin"))?;
highlighter.load_theme_json(&std::fs::read_to_string("github-dark.json")?)?;
let html = highlighter.code_to_html(
    "fn main() {}",
    &oxlight::HighlightOptions::new("rs", "github-dark"),
)?;
```

The constructor reads the catalog. A grammar is decompressed and parsed when
first looked up or needed by the highlighter, then cached on that highlighter.
The catalog includes Shiki's language IDs, aliases and required dependencies.
Embedded languages need no activation: a Markdown fence is highlighted in its
own language, which Shiki only does once that language is loaded. As in Shiki
with Vue loaded, Vue directives and `{{ }}` are also highlighted in Markdown
outside code blocks. Explicit registrations take priority over bundled ones.

The generator reads the package installed by `npm ci` by default. Pass
`--upstream /path/to/extracted/package` to use an extracted copy of
`tm-grammars` 1.34.1. The generator always includes the package's `NOTICE` in
the `.NOTICE` file next to the pack. The grammars retain their upstream licenses.

## Options

`HighlightOptions` mirrors Shiki's options:

| Shiki | oxlight |
| --- | --- |
| `lang`, `theme` | `HighlightOptions::new(lang, theme)` |
| `themes`, `defaultColor`, `cssVariablePrefix`, `colorsRendering` | `HighlightOptions::with_themes(lang, [...])`, `ThemeSelection::Multiple` |
| `colorReplacements` | `color_replacements` |
| `tokenizeMaxLineLength`, `tokenizeTimeLimit` | `tokenize_max_line_length`, `tokenize_time_limit` |
| `mergeWhitespaces`, `mergeSameStyleTokens` | `merge_whitespaces`, `merge_same_style_tokens` |
| `tabindex`, `rootStyle` | `tabindex`, `root_style` |
| `includeExplanation: 'scopeName'` | `include_scopes` |
| `transformers` (the transformers of `@shikijs/transformers`) | `transformers`, see below |
| `meta: { __raw }` | `meta` |

By default, `code_to_tokens` keeps the grammar's whitespace tokens and
`code_to_html` merges whitespace-only tokens into the next token. Set
`merge_whitespaces` to `MergeWhitespaces::Merge`, `Keep`, or `Never` to
choose the same behavior for both methods.

### Transformers

`code_to_html` and `code_to_lines` apply the transformers of
`@shikijs/transformers`, in the order given, with their default options:

| Shiki | oxlight | Effect |
| --- | --- | --- |
| `transformerNotationDiff()` | `Transformer::NotationDiff` | `// [!code ++]`, `// [!code --]` |
| `transformerNotationHighlight()` | `Transformer::NotationHighlight` | `// [!code highlight]`, `// [!code hl:3]` |
| `transformerNotationWordHighlight()` | `Transformer::NotationWordHighlight` | `// [!code word:Hello]`, `// [!code word:Hello:1]` |
| `transformerNotationFocus()` | `Transformer::NotationFocus` | `// [!code focus]` |
| `transformerNotationErrorLevel()` | `Transformer::NotationErrorLevel` | `// [!code error]`, `warning`, `info` |
| `transformerRenderWhitespace()` | `Transformer::RenderWhitespace` | spaces and tabs as `.space` / `.tab` spans |
| `transformerRenderIndentGuides()` | `Transformer::RenderIndentGuides` | indentation as `.indent` spans, `{indent:4}` in `meta` |
| `transformerRenderLineNumber()` | `Transformer::RenderLineNumber` | `<span class="line-number">1</span>` in each line |
| `transformerMetaHighlight()` | `Transformer::MetaHighlight` | `{1,3-5}` in `meta` |
| `transformerMetaWordHighlight()` | `Transformer::MetaWordHighlight` | `/Hello/` in `meta` |
| `transformerRemoveComments()` | `Transformer::RemoveComments` | drops comments (no `includeExplanation` needed) |
| `transformerRemoveLineBreak()` | `Transformer::RemoveLineBreak` | drops the `\n` between lines |
| `transformerRemoveNotationEscape()` | `Transformer::RemoveNotationEscape` | `[\!code ...]` shows as `[!code ...]` |
| `transformerStyleToClass()` | `Transformer::StyleToClass` | `__shiki_` classes, CSS from `Highlighter::style_to_class_css` |

```rust
use oxlight::{HighlightOptions, Transformer};

let mut options = HighlightOptions::new("typescript", "github-dark");
options.transformers = vec![Transformer::NotationDiff, Transformer::NotationFocus];
let html = highlighter.code_to_html("const a = 1 // [!code ++]", &options)?;
```

The notation comments are removed from the output, and a line holding only a
notation is dropped. Style the classes (`.line.diff.add`, `.has-focused
.line:not(.focused)`...) as the Shiki documentation shows.

`Transformer::StyleToClass` keeps its classes in the highlighter, like the
registry of the Shiki transformer: `style_to_class_css()` returns the CSS of
every class made so far, and `clear_style_to_class()` forgets them.

`Transformer::name` and `FromStr` use the names of `@shikijs/transformers`
(`notation-diff`, `notation-highlight-word`, `render-whitespace`,
`style-to-class`...), with or without the `@shikijs/transformers:` prefix,
for bindings that take them as strings.

`transformerNotationMap` and `transformerCompactLineOptions` need options
(class maps, line lists) and have no `Transformer`. Custom transformers are
not supported.

To write your own markup, `code_to_lines` returns the same result as
`code_to_html` before rendering (Shiki's `codeToHast`): the `<pre>` classes
and style, then each remaining line with its classes and its spans (tokens,
and the spans that the transformers add, split or wrap).

```rust
let code = highlighter.code_to_lines("const a = 1 // [!code ++]", &options)?;
assert_eq!(code.class, "shiki github-dark has-diff");
assert_eq!(code.lines[0].class, "line diff add");
```

## Differences with Shiki

- Token offsets are **UTF-8 byte offsets**, not UTF-16 offsets.
- A regex that the engine cannot compile never matches, instead of failing the
  whole highlighting.
- Transformers that Shiki cannot run without crashing (an empty indent
  guide read by `transformerRenderWhitespace` or by a notation) skip the
  empty span instead.
- An empty line gets at most 100 indent guides from
  `transformerRenderIndentGuides`, so that a short input cannot produce a huge
  output.
- Not ported yet: custom transformers and decorations, the `ansi` language,
  the `inline` structure, grammar state across calls, explanations with theme
  settings.

## Compatibility testing

`tests/golden.rs` compares the HTML of oxlight with the HTML of Shiki 4.6
for 11 samples, 10 languages and 8 themes, plus a light/dark rendering.
`tests/transformers.rs` compares the transformers with
`@shikijs/transformers` 4.6 on 61 cases. The fixtures are generated from the
real Shiki:

```sh
cd scripts/fixtures
npm install
npm run generate
node transformers.mjs
```

`tests/corpus.rs` runs the same comparison on any directory of files, prepared
with `node scripts/fixtures/corpus.mjs <dir>`:

```sh
OXLIGHT_CORPUS=<dir> cargo test --release --test corpus -- --nocapture
```

## Performance

**Against Shiki.** With the same grammars and themes, so the same work and
the same HTML, oxlight 0.2.0 highlights 5 to 13 times faster than Shiki 4.6
in Node. Best of 15 runs, same machine (4 vCPU cloud container), two
alternated sessions averaged, measured on 2026-12-11:

| Input | oxlight 0.2.0 | Shiki 4.6, Node 22 | Speedup |
| --- | ---: | ---: | ---: |
| Rust, 267 KB, `github-dark` | 42 ms | 371 ms | **8.8×** |
| Rust, 267 KB, `github-light` and `github-dark` | 60 ms | 780 ms | **13×** |
| JSON, 341 KB | 32 ms | 163 ms | **5.1×** |
| JavaScript, 49 KB | 15 ms | 103 ms | **6.8×** |

**Gains of ferroni's scanner** (oxlight 0.2.0, against 0.1.3 plus #33 to #35).
oxlight used to run one
Oniguruma (C) search per pattern of a rule and keep the leftmost match. It now
hands each rule's patterns to the multi-pattern `Scanner` of
[ferroni](https://crates.io/crates/ferroni), which compiles them once, skips
most start positions with a shared DFA prefilter, and caches results per line.
Same files, same HTML:

| Input | Oniguruma | ferroni | Change |
| --- | ---: | ---: | ---: |
| Rust, one theme | 82.8 ms | 42.4 ms | **×2.0** |
| Rust, two themes | 108.4 ms | 59.9 ms | **×1.8** |
| JSON, one theme | 67.0 ms | 31.9 ms | **×2.1** |
| JavaScript, one theme | 69.8 ms | 15.1 ms | **×4.6** |
| 200 files, 17 languages, warm | 3.24 s | 0.50 s | **×6.5** |
| Same, first pass (grammar compilation included) | 4.50 s | 1.45 s | **×3.1** |

**Against oxlight 0.1.3**, the previous release, 0.2.0 (#33 to #37) is 4.3
times faster on Rust with one theme (181 → 42 ms on 225 KB), 2.9 times with
two themes (213 → 72 ms) and 1.6 times on JSON (74 → 46 ms), with the same
HTML (oxmark's
[whole-stack comparison](https://github.com/oxmark/oxmark/blob/main/docs/performance.md#whole-stack-comparison-2026-12-12),
2026-12-12).

The [comparison](docs/performance.md#comparison-with-shiki-and-syntect) and
[ferroni's scanner](docs/performance.md#ferronis-scanner-2026-12-11) have the
commands to rerun these tables; the rest of `docs/performance.md` tracks
oxlight's own optimizations.

## Credits

oxlight translates code from [vscode-textmate](https://github.com/microsoft/vscode-textmate)
(© Microsoft Corporation) and [Shiki](https://github.com/shikijs/shiki)
(© Pine Wu, Anthony Fu), both under the MIT license. See [NOTICE](NOTICE).

Other Rust ports of Shiki were looked at: [`shiki`](https://github.com/cnlancehu/shiki)
(MIT OR Apache-2.0) and [`irosashi`](https://github.com/frostybee/irosashi) (MIT).

## License

[Apache License 2.0](LICENSE).

---

Oxmark is maintained by [Cigalis](https://cigalis.fr).
