# Changelog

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
