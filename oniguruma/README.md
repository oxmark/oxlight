# Vendored Oniguruma

This directory holds [Oniguruma](https://github.com/kkos/oniguruma) 6.9.10
(BSD 2-Clause, see `COPYING`), taken from the `onig_sys` 69.9.3 crate. Only the
sources that the UTF-8 encoding needs are kept.

oxlight builds it itself (`build.rs`) instead of depending on the `onig`
crate, for two reasons:

- **A reusable match stack.** `regexec.patch` is the one change to the
  upstream sources. Upstream, every search that reaches the matcher starts its
  backtracking stack on `alloca` and copies it to a fresh heap allocation at
  the end of `match_at()`, then frees it: a `malloc`, a 5 KB `memcpy` and a
  `free` per search. The patch adds `onig_search_with_stack_cache()`, which
  takes the stack from a buffer that the caller keeps between searches
  (`OnigStackCache`, grown when a regex needs more pointer slots, given back
  after the search, and freed instead when it grew past 64 KB), and
  `onig_free_stack_cache()`. Searches without a cache behave as upstream.
- **Private symbols.** `oxl_prefix.h` renames every global symbol with an
  `oxl_` prefix. Each C file is compiled through a wrapper that includes it
  first, so this copy can be linked next to the `onig` crate or a system
  Oniguruma.

To update Oniguruma: copy the same files from the new release, apply
`regexec.patch`, run `scripts/oniguruma_prefix.sh` from the repository root to
regenerate `oxl_prefix.h`, and check the struct layouts bound in `src/onig.rs`.
