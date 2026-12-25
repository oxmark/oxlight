# Repository Guidelines

## Project Structure

Oxlight is a Rust library for syntax highlighting with TextMate grammars and VS Code themes. `src/lib.rs` defines the public API through re-exports. `src/highlighter.rs` coordinates highlighting, `src/grammar/` handles grammar compilation and tokenization, and `src/regex.rs` implements the scanner on top of [ferroni](https://crates.io/crates/ferroni)'s multi-pattern `Scanner` (a pure Rust Oniguruma port), and `src/onig.rs` wraps ferroni's `Regex` for the transformers. Theme matching, token processing, and HTML rendering live in `src/theme.rs`, `src/tokens.rs`, and `src/html.rs`. The runnable example is in `examples/highlight.rs`. Test assets live in `tests/fixtures/` and their generators in `scripts/fixtures/`.

## Build and Development

- `cargo build` builds the library. Keep changes compatible with Rust 1.94, the minimum supported version.
- `cargo run --example highlight -- <language.json> <theme.json> <lang> <file>` prints highlighted HTML. Pass additional grammar JSON paths before the theme for embedded languages.
- `cargo fmt --all --check` checks formatting. `cargo clippy --all-targets --all-features -- -D warnings` runs the lint check; CI also runs it without `--all-features`.
- `RUSTDOCFLAGS="-D warnings" cargo doc --no-deps --all-features` builds the public API documentation as CI does.

## Coding Style

Follow Rust 2021 conventions and use `cargo fmt --all` for standard four-space indentation. Use `snake_case` for modules and functions and `UpperCamelCase` for types. Document new public items with Rustdoc. Keep LF line endings so the golden tests compare reliably across platforms.

## Testing

Run `cargo test --all-targets --all-features` for unit and integration tests and `cargo test --doc --all-features` for doctests. Put private logic tests in inline `#[cfg(test)]` modules and public API regressions in `tests/api.rs` or the relevant integration suite. Name tests for the behavior they verify, such as `single_theme_matches_shiki`. Fuzz with `cargo +nightly fuzz run highlight -O fuzz/corpus/highlight fuzz/seeds/highlight -- -timeout=10` (install with `cargo install cargo-fuzz`); a weekly workflow runs it too.

`tests/golden.rs` compares HTML byte for byte with Shiki. Use `<name>.<language>.txt` for new samples in `tests/fixtures/samples/`. Regenerate reference outputs with `(cd scripts/fixtures && npm ci && npm run generate)` and review the fixture diff.

## Commits and Pull Requests

Use short Conventional Commit subjects such as `fix: keep LF line endings in fixtures on Windows`. In the PR description, explain the behavior change, summarize verification, and link related issues when available. For rendering changes, include a representative output example or point to the affected fixture.
