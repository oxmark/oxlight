# Changelog

## [0.3.4](https://github.com/oxmark/oxlight/compare/v0.3.3...v0.3.4) (2026-12-25)


### Features

* highlight Vue directives and the languages embedded in Markdown ([#55](https://github.com/oxmark/oxlight/issues/55)) ([0254c26](https://github.com/oxmark/oxlight/commit/0254c26a49de13cba46461f1f2711cd07c9a7575))


### Bug Fixes

* bound recursive patterns and nested captures ([#57](https://github.com/oxmark/oxlight/issues/57)) ([d7333c5](https://github.com/oxmark/oxlight/commit/d7333c5fa7247c8316440ebd3600c416256a9fd2))
* bound the memory and time of transformers and injections on hostile input ([#60](https://github.com/oxmark/oxlight/issues/60)) ([131a726](https://github.com/oxmark/oxlight/commit/131a7263bd3dbf44dde528d40d8aaeab0bd6ce3b))

## [0.3.3](https://github.com/oxmark/oxlight/compare/v0.3.2...v0.3.3) (2026-12-17)


### Performance Improvements

* **grammar:** memoize scope stack pushes per document ([#50](https://github.com/oxmark/oxlight/issues/50)) ([1da1783](https://github.com/oxmark/oxlight/commit/1da1783fd8ba9000f0fe7e9976c47d62ba478fa2))

## [0.3.2](https://github.com/oxmark/oxlight/compare/v0.3.1...v0.3.2) (2026-12-15)


### Bug Fixes

* handle deeply nested and repetitive input in linear time ([1ee1cd0](https://github.com/oxmark/oxlight/commit/1ee1cd0ecb608396307c9a63cfe0f494e81e1f42))
* handle deeply nested and repetitive input in linear time ([#48](https://github.com/oxmark/oxlight/issues/48)) ([1ee1cd0](https://github.com/oxmark/oxlight/commit/1ee1cd0ecb608396307c9a63cfe0f494e81e1f42))

## [0.3.1](https://github.com/oxmark/oxlight/compare/v0.3.0...v0.3.1) (2026-12-14)


### Miscellaneous Chores

* follow Shiki 4.6.1 ([#46](https://github.com/oxmark/oxlight/issues/46)) ([d944f50](https://github.com/oxmark/oxlight/commit/d944f50831d158829ce6a80130a643a32defe2ee)), closes [#21](https://github.com/oxmark/oxlight/issues/21) [#22](https://github.com/oxmark/oxlight/issues/22)

## [0.3.0](https://github.com/oxmark/oxlight/compare/v0.2.0...v0.3.0) (2026-12-12)


### ⚠ BREAKING CHANGES

* HighlightedLine has children (LineNode spans and text) instead of tokens, and HighlightedCode gains style and line_breaks.

### Features

* port the remaining transformers of @shikijs/transformers ([#39](https://github.com/oxmark/oxlight/issues/39)) ([47e557d](https://github.com/oxmark/oxlight/commit/47e557dc798ec376d6db6c9202d4e2cc0fea0b03))

## [0.2.0](https://github.com/oxmark/oxlight/compare/v0.1.3...v0.2.0) (2026-12-12)


### ⚠ BREAKING CHANGES

* replace Oniguruma with ferroni's multi-pattern scanner ([#37](https://github.com/oxmark/oxlight/issues/37))

### Performance Improvements

* replace Oniguruma with ferroni's multi-pattern scanner ([#37](https://github.com/oxmark/oxlight/issues/37)) ([73efe10](https://github.com/oxmark/oxlight/commit/73efe108df6bb9ce639360cfbb49c9195805572b))
* reset Oniguruma capture slots lazily between start positions ([#35](https://github.com/oxmark/oxlight/issues/35)) ([3caaef4](https://github.com/oxmark/oxlight/commit/3caaef468b6aaf0722ead5be81fb99a061669bd7))
* skip regexes that cannot match a line ([#34](https://github.com/oxmark/oxlight/issues/34)) ([4e70325](https://github.com/oxmark/oxlight/commit/4e703258123cd8c2d85155d6a3e544d0c22b38b7))
* tokenize once for all themes ([#33](https://github.com/oxmark/oxlight/issues/33)) ([22b3a1c](https://github.com/oxmark/oxlight/commit/22b3a1c9c2a1e72defcd2d1f2333540e05e93e0f))

## [0.1.3](https://github.com/oxmark/oxlight/compare/v0.1.2...v0.1.3) (2026-12-11)


### Features

* expose transformed lines with code_to_lines and transformer names ([#31](https://github.com/oxmark/oxlight/issues/31)) ([5171a46](https://github.com/oxmark/oxlight/commit/5171a46c6f38c26db8216930622f5fdd7096a007))


### Bug Fixes

* ignore the tokenize time limit on wasm32-unknown-unknown ([#29](https://github.com/oxmark/oxlight/issues/29)) ([560c84e](https://github.com/oxmark/oxlight/commit/560c84efdce41ec94ead8ccc4e272a521ac0bd22))

## [0.1.2](https://github.com/oxmark/oxlight/compare/v0.1.1...v0.1.2) (2026-12-09)


### Performance Improvements

* search with onig_search to skip the per-call match parameter ([#23](https://github.com/oxmark/oxlight/issues/23)) ([7104929](https://github.com/oxmark/oxlight/commit/71049298a7a1d85dc0afb40331ab46d27dbf0506))
* tokenize themes on threads and hash scan caches with FxHash ([#26](https://github.com/oxmark/oxlight/issues/26)) ([8a789c8](https://github.com/oxmark/oxlight/commit/8a789c82e8cf7b57459c51326a2ace946fc160d1))
* vendor Oniguruma with a match stack reused across searches ([#25](https://github.com/oxmark/oxlight/issues/25)) ([d064b46](https://github.com/oxmark/oxlight/commit/d064b46672b890c5560849d7a65621ea79da21d7))

## [0.1.1](https://github.com/oxmark/oxlight/compare/v0.1.0...v0.1.1) (2026-12-06)


### Features

* follow Shiki 4.6.0 and tm-grammars 1.32.22 ([#11](https://github.com/oxmark/oxlight/issues/11)) ([24ace73](https://github.com/oxmark/oxlight/commit/24ace73ac6117b4f03f3953fa61598338af00841))
* port the line transformers of @shikijs/transformers ([#13](https://github.com/oxmark/oxlight/issues/13)) ([e840ba2](https://github.com/oxmark/oxlight/commit/e840ba2e29196f76eed8a3c34851b9b276771710))

## 0.1.0 (2026-12-01)


### Features

* add lazy embedding for Shiki grammars ([#6](https://github.com/oxmark/oxlight/issues/6)) ([c6af59f](https://github.com/oxmark/oxlight/commit/c6af59fbbde78e6579474aaa8b8433899665ef11))
* port Shiki's highlighting core to Rust ([535679a](https://github.com/oxmark/oxlight/commit/535679a2d3284a9d4b6d22fbcfeffcd57776b387))


### Bug Fixes

* address all 13 Oxlight audit findings ([#4](https://github.com/oxmark/oxlight/issues/4)) ([bf7fbe7](https://github.com/oxmark/oxlight/commit/bf7fbe709abd3770462c4acca482496aaa774062))
* keep LF line endings in fixtures on Windows ([0ccf04e](https://github.com/oxmark/oxlight/commit/0ccf04ea68849872e1c73913a2881a71d0ece4b3))
* keep LF line endings in fixtures on Windows ([0ccf04e](https://github.com/oxmark/oxlight/commit/0ccf04ea68849872e1c73913a2881a71d0ece4b3))


### Performance Improvements

* **oxlight:** speed up syntax highlighting ([#5](https://github.com/oxmark/oxlight/issues/5)) ([8eb4490](https://github.com/oxmark/oxlight/commit/8eb44908971d7a2e860f5fcdb117c6def6b3e081))
