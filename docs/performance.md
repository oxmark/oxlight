# Oxlight performance

## Benchmark setup

The measured baseline was `da516bf`. Commit `bf7fbe7` has the identical Git tree and is the baseline for reproduction. Both revisions used the same benchmark harness, lockfile, and default Cargo bench profile on macOS 27.2.1 arm64, Apple M5 Max, with Rust 1.98.1. Most workloads reuse a loaded highlighter and prime one request before timing. The harness calibrates the iteration count after a 40 ms warmup. The comparison runs six fresh process pairs in alternating order and takes the median of five timed samples per process. The table reports the median process result on each side, the median paired speedup, and its observed range. Measurements include constructing and dropping the result.

- `load_assets` parses and registers eight grammar bundles and two themes from memory.
- `cold_rust_html` registers a previously parsed Rust grammar, parses a theme, and highlights one snippet on a fresh highlighter. It includes lazy grammar and regex compilation.
- `*_large` highlighting workloads repeat small checked-in snippets. `rust_source_*` uses varied Rust from the example and integration tests. `json_html_long_line` uses a minified JSON array with multibyte strings.
- `rust_html_four_threads` highlights four Rust documents on a shared highlighter. Timings are for the entire batch and include thread creation and joining.
- Highlighting uses the default 500 ms per-line deadline. The scopes and adjacent-style merging cases enable those options explicitly.

## Before and after

| Workload | Input bytes | Before (ms) | After (ms) | Speedup | Pair range |
| --- | ---: | ---: | ---: | ---: | ---: |
| `load_assets` | 592,752 | 2.1917 | 1.9112 | 1.14× | 1.11–1.21× |
| `cold_rust_html` | 679 | 1.0826 | 0.8622 | 1.26× | 1.20–1.29× |
| `rust_tokens_short` | 679 | 0.4887 | 0.2952 | 1.69× | 1.63–1.72× |
| `rust_html_short` | 679 | 0.5066 | 0.2925 | 1.75× | 1.71–1.92× |
| `rust_tokens_large` | 32,592 | 23.4140 | 13.8067 | 1.68× | 1.59–1.77× |
| `rust_scopes_large` | 32,592 | 25.7341 | 15.3663 | 1.67× | 1.59–1.78× |
| `rust_html_large` | 32,592 | 24.4965 | 13.8173 | 1.76× | 1.48–1.80× |
| `rust_source_html` | 8,486 | 4.7691 | 3.0601 | 1.54× | 1.42–1.69× |
| `rust_source_merged_html` | 8,486 | 4.9939 | 3.0619 | 1.63× | 1.55–1.69× |
| `typescript_html_large` | 18,464 | 25.4700 | 19.5719 | 1.31× | 1.22–1.32× |
| `json_html_large` | 21,216 | 4.9695 | 3.2754 | 1.52× | 1.50–1.57× |
| `json_html_long_line` | 7,686 | 2.3810 | 1.6469 | 1.42× | 1.36–1.49× |
| `rust_dual_html_large` | 32,592 | 52.1349 | 28.8309 | 1.80× | 1.64–1.94× |
| `plain_html_large` | 7,680 | 0.0294 | 0.0167 | 1.78× | 1.72–1.81× |
| `rust_html_four_threads` | 130,368 | 34.6309 | 21.7567 | 1.59× | 1.58–1.73× |

A separate release check covered the cache-eviction fix using a 48 KB line and 64 grammar injections. The median across three runs fell from 160.5 ms on the baseline to 108.7 ms after the fix, with all 12,000 keyword spans rendered in both cases. The initial performance pass had reached the 500 ms deadline after styling roughly 1,000 of those spans.

## Changes retained

A two-second CPU sample of the baseline suite showed frequent clock reads, native regex execution, and allocation. The scanner changes target those costs before the parser and renderer changes address Rust-side work.

- The scanner reuses an Oniguruma capture region and preserves match data for the positions it can reuse. It reads the deadline before each native search and before returning a scan result. Cache-only candidates avoid clock reads.
- Line text, raw token storage, and search buffers are reused within a document. Line numbers invalidate previous results, and capture retokenization keeps separate entries for truncated input. Search entries stay available for the whole active line. On the next line, prefix entries are cleared and the full-line cache is cleared if it exceeded 64 scanners.
- Fixed scanner sets are indexed by rule ID and initialized with `OnceLock`. Lookups for these sets require no shared mutex or string hash. Dynamic backreferences use the bounded scanner map.
- Tokens borrow source slices and resolved colors internally. The public token API creates owned strings at the boundary. HTML writes escaped text and style declarations directly into the output buffer. Multi-theme alignment produces the combined tokens as it walks the per-theme boundaries.
- Document-local scope and state stacks use `Rc`, with copy-on-write for frame updates. Grammar compilation borrows pattern lists and clones a repository layer list only when a nested rule adds a layer. Static scope names are borrowed until a scope frame needs ownership.
- Raw grammar parsing visits each rule's JSON fields in one pass, avoiding repeated map lookups for absent fields.

## Rust performance inventory

| Technique | Where it fits in Oxlight | Trade-off to measure |
| --- | --- | --- |
| Borrow slices, use moves, and defer ownership | Use `&str` for source and color data, move scope vectors into their result, and use `Cow<str>` for scope names that occasionally substitute captures. Applied. | Lifetimes stay within a request. The public API owns its output. |
| Keep small, bounded data inline | CSS declarations use a fixed array. For regex captures, an inline buffer with heap spill could reduce allocations for small matches. | Inlining storage into every cache entry increases its stride and may hurt cache density. |
| Reuse heap capacity | Retain line, token, and regex buffers for successive lines. Size output vectors with counts already available. Applied. | Capacity follows the largest line or scanner set used during a request. Measure peak memory on very long or diverse input. |
| Use contiguous indexes and compact hot entries | Index fixed scanner sets by rule ID. Keep regex metadata adjacent to the regex and use a single-word miss sentinel in the cache. Applied. | Dense indexing costs two lazy slots per compiled rule. Compare against a sparse layout for grammars with many inactive rules. |
| Remove synchronization from local work | Use `Rc` for scope and state frames confined to a request. Keep shared compiled resources thread-safe. Use `OnceLock` for immutable compiled scanners. Applied. | Benchmark shared highlighters under concurrent loads as well as serial calls. |
| Skip work with safe reuse | Cache leftmost match positions on the same line, respecting `\G` and retokenization bounds. Keep lazy regex compilation. Applied. | Oniguruma searches still account for much of the highlighted path. Evaluate any batching or prefilter against precedence, captures, and anchor behavior. |
| Write into the destination | Append contiguous byte slices and escape ASCII delimiters at UTF-8 boundaries. Render styles without intermediate CSS strings on the normal HTML path. Applied. | For very long plain spans, benchmark library byte-search primitives or SIMD on supported targets. |
| Parse directly into the desired representation | A typed or streaming grammar loader could reduce the intermediate JSON tree and string copies. | Preserve selector order, duplicate-key behavior, and the public `from_object` API. Asset loading needs its own workload. |
| Separate cold and warm work | Prepare and share highlighters for repeated requests. Measure parsing and first-use compilation independently. Applied in the benchmark. | Eager compilation exchanges first-use latency for startup time and memory. |
| Tune the final binary | Compare ThinLTO, codegen units, and CPU tuning at the application workspace root. PGO is another option with a representative training workload. | CPU-specific builds limit portability. Compiler tuning changes compile times and can affect languages differently. |
| Inspect code generation before using unsafe code | Prefer slice iterators and compact layouts that let the optimizer remove bounds checks. Profile and inspect assembly before considering unchecked indexing or FFI changes. | Keep changes only when they improve an end-to-end workload and there is a clear correctness argument. |

References for the [benchmark optimization barrier](https://doc.rust-lang.org/std/hint/fn.black_box.html), [vector allocation and capacity](https://doc.rust-lang.org/std/vec/struct.Vec.html#guarantees), [lazy synchronization](https://doc.rust-lang.org/std/sync/struct.OnceLock.html), [Cargo profiles](https://doc.rust-lang.org/cargo/reference/profiles.html), and [profile-guided optimization](https://doc.rust-lang.org/rustc/profile-guided-optimization.html).

## Compiler tuning

Before the cache-eviction fix, four process pairs compared the initial performance implementation under the default bench profile and with ThinLTO, one codegen unit, and `-C target-cpu=native`. The tuned build measured 13.52 ms for large Rust HTML, 28.19 ms for dual-theme Rust HTML, and 19.50 ms for the four-document batch. Their median paired speedups were 1.04×, 1.09×, and 1.10× respectively. Large JSON gained 1.01×. The repository uses the default profile for portable builds.

```sh
RUSTFLAGS="-C target-cpu=native" CARGO_PROFILE_BENCH_LTO=thin \
  CARGO_PROFILE_BENCH_CODEGEN_UNITS=1 cargo bench --locked --bench highlight
```

## Comparison with Shiki and syntect

`scripts/comparison` is a separate crate (outside the package and the
workspace) that times code-to-HTML highlighting with oxlight and syntect on
one file; `scripts/fixtures/bench-shiki.mjs` does the same with Shiki in
Node. Both report the best of 15 runs after 3 warm-up runs. A last argument
`dual` renders `github-light` and `github-dark` together (oxlight and Shiki
only).

```sh
(cd scripts/comparison && cargo run --release -- <file> rust rs [dual])
(cd scripts/fixtures && npm ci && node bench-shiki.mjs <file> rust [dual])
```

oxlight and Shiki use the same grammars and themes (`tests/fixtures`), so
they do the same work and produce the same HTML. syntect uses its own
Sublime syntaxes and `base16-ocean.dark`: a different grammar does different
work, so its row is a direction only. It is built with the pure-Rust
`fancy-regex` engine.

Inputs:

- **Rust**: 201 KB, oxlight's `src/*.rs` and `src/*/*.rs` at `96672d3`,
  concatenated.
- **JSON**: 341 KB, the `rust`, `typescript`, `javascript` and `json`
  grammars of `tests/fixtures/langs`, concatenated.
- **JavaScript**: 48 KB, Shiki 4.6.0's `dist/*.mjs` (from
  `scripts/fixtures/node_modules/shiki`), concatenated.

This table is the state of 2026-12-08, with Oniguruma. For oxlight 0.2.0
(ferroni), see [ferroni's scanner](#ferronis-scanner-2026-12-11): 5 to 13
times faster than Shiki on the same inputs.

Linux x86_64 cloud container (4 vCPU Xeon @ 2.30 GHz), Rust 1.97.0,
Node 22.23, measured on 2026-12-08 at `8a789c8`. Shared cloud hosts are
noisy, so read the ratios. Two alternated sessions, averaged:

| Input | oxlight | Shiki 4.6 (Node, Oniguruma wasm) | syntect 5.3 (fancy-regex) | oxlight vs Shiki |
| --- | ---: | ---: | ---: | ---: |
| Rust, one theme | 118.0 ms | 276.7 ms | 346.3 ms | 2.3× |
| Rust, two themes | 134.2 ms | 549.3 ms | — | 4.1× |
| JSON, one theme | 58.1 ms | 148.9 ms | 71.8 ms | 2.6× |
| JavaScript, one theme | 84.0 ms | 96.7 ms | 87.9 ms | 1.15× |

On JavaScript, the time goes almost entirely into Oniguruma searches, which
both engines run (natively here, as WebAssembly in Shiki). With two themes,
Shiki tokenizes the code once per theme, one after the other; oxlight did
the same work on one thread per theme at the time, and now matches the grammar
once for all themes (see [One pass for all themes](#one-pass-for-all-themes-2026-12-11)).

## Experiment: Oniguruma RegSet (not retained)

`Scanner` runs one Oniguruma search per pattern and keeps the leftmost match.
Oniguruma also has a RegSet API (`onig_regset_search` with
`ONIG_REGSET_POSITION_LEAD`) that searches a whole pattern list in one pass
and returns the leftmost match, the lowest index winning ties. That is exactly
the scanner's rule. A spike on 2026-12-03 compiled every scanner a second time
into an `OnigRegSet` through `onig_sys` (the `onig` crate does not wrap it),
kept it behind a `Mutex` with a `try_lock` fallback, and used it instead of the
per-pattern loop. With the set used for every search, all golden and grammar
tests still passed, so the semantics match.

Timings (best of 5, ns/op, Linux x86_64 cloud container, 4 vCPU):

| Workload | Per-pattern (current) | RegSet, every line | RegSet, lines up to 512 bytes |
| --- | ---: | ---: | ---: |
| `rust_html_large` | 28.9 M | 46.4 M (+61%) | 45.0 M (+56%) |
| `rust_source_html` | 5.84 M | 9.10 M (+56%) | 8.81 M (+51%) |
| `typescript_html_large` | 45.0 M | 33.7 M (-25%) | 34.3 M (-24%) |
| `json_html_large` | 5.44 M | 5.29 M (-3%) | 5.23 M (-4%) |
| `json_html_long_line` | 2.51 M | 43.5 M (+17×) | 2.48 M (-1%) |
| `cold_rust_html` | 2.02 M | 3.35 M (+66%) | |

The per-pattern loop wins because of `ScanCache`: a pattern searched from
`from` with a match at `m` gives the same match for any start up to `m`, so
most searches after the first on a line are free, and the loop stops at the
first pattern that matches at the start position. A RegSet search returns
only the winning regex, so it cannot fill that cache and has to rescan every
pattern from each new position. That is why long lines collapse. Building the
set also doubles compilation, which shows in `cold_rust_html`.

The TypeScript grammar is the exception: its scanners are long lists whose
cached results are rarely reusable, and the single pass saves a quarter of the
time. A per-scanner choice (for example, switching to the set once a scanner's
cache hit rate stays low) could capture that gain without the losses, but it
adds unsafe FFI and a second compiled copy of every grammar. It is not worth
it until a real workload is dominated by such grammars.

## Correctness checks

All targets passed on Rust 1.98.1 and 1.82.0. The tests cover 90 checked-in Shiki reference outputs and include regressions for capture reuse, escaped CSS, UTF-8 offsets, and concurrent first use. A separate release-mode corpus matched Shiki 3.23.0 across 14 files and three themes on both revisions. Formatting, Clippy, doctests, documentation generation, and package verification also passed.

## Reproduce

Run the current suite or a named subset.

```sh
cargo bench --locked --bench highlight
cargo bench --locked --bench highlight -- rust_html
```

To compare with the baseline, build the same harness against the original sources. Run these commands from the repository root with Python 3 available.

```sh
bench_dir=$(mktemp -d)
mkdir "$bench_dir/before"
git archive bf7fbe7 | tar -x -C "$bench_dir/before"
cp Cargo.toml "$bench_dir/before/"
cp -R benches "$bench_dir/before/"
cp examples/highlight.rs "$bench_dir/before/examples/"
cp tests/golden.rs tests/grammar.rs "$bench_dir/before/tests/"
cp -R tests/fixtures "$bench_dir/before/tests/"

CARGO_TARGET_DIR="$bench_dir/before-target" cargo bench \
  --manifest-path "$bench_dir/before/Cargo.toml" --locked --bench highlight --no-run
CARGO_TARGET_DIR="$bench_dir/after-target" cargo bench --locked --bench highlight --no-run

before_executable=$(find "$bench_dir/before-target/release/deps" -maxdepth 1 -type f -name 'highlight-*' ! -name '*.d')
after_executable=$(find "$bench_dir/after-target/release/deps" -maxdepth 1 -type f -name 'highlight-*' ! -name '*.d')
python3 scripts/compare-performance.py "$before_executable" "$after_executable" \
  --raw-dir "$bench_dir/timings"
```

The baseline manifest copy adds the benchmark target. Its dependencies match the baseline lockfile. The comparator verifies workload names and sizes across both binaries before reporting a comparison.

## Searching without a per-call match parameter (2026-12-08)

A callgrind profile of highlighting Rust showed that `onig::Regex::search_with_param`
spent about 9% of all instructions outside the regex engine: the `onig` crate
takes its `MatchParam` by value, so every search allocated, initialized and
freed an `OnigMatchParam`. `onig_search` does the same search with default
parameters kept on the C stack. The `onig` crate does not expose its raw
regex, so `src/regex.rs` now compiles patterns into a small `RawRegex`
wrapper (`onig_new` with the same options and syntax, `onig_search`,
`onig_free`) through `onig_sys`. The first compilation still goes through
`onig::Regex`, under that crate's lock, so Oniguruma's global initialization
stays thread safe when other code in the process uses `onig`.

Instructions per `code_to_html` call (callgrind, `github-dark`, no time limit
so that valgrind's slowdown cannot trip the per-line deadline, Linux x86_64,
Rust 1.97.0):

| Input | Bytes | Before | After | Change |
| --- | ---: | ---: | ---: | ---: |
| Rust (oxlight sources) | 40,000 | 251.8 M | 221.5 M | -12.1% |
| TypeScript sample ×40 | 23,080 | 500.8 M | 461.5 M | -7.9% |
| JavaScript (fixture scripts) | 18,172 | 384.1 M | 361.2 M | -6.0% |
| JSON sample ×40 | 8,840 | 25.0 M | 22.6 M | -9.4% |
| Python sample ×30 | 14,940 | 175.9 M | 158.0 M | -10.1% |
| PHP sample ×30 | 27,720 | 493.7 M | 449.0 M | -9.0% |
| Markdown sample ×30 | 8,730 | 73.9 M | 64.9 M | -12.1% |

Wall clock for the 201 KB Rust file, median of five alternating runs:
201 ms before, 163 ms after.

Another 9% goes to Oniguruma's own match stack: at the end of the first
`match_at` of a search, `STACK_SAVE` copies the alloca'd stack (160 entries)
to the heap, so each search that reaches the matcher does a `malloc`, a 5 KB
`memcpy` and a `free`. Oniguruma offers no API to keep that stack between
searches, so removing it would need a patched Oniguruma build.

## Patched Oniguruma with a reusable match stack (2026-12-08)

oxlight now builds a vendored Oniguruma 6.9.10 (`oniguruma/`, see its
README) with one patch: `onig_search_with_stack_cache()` takes the matcher's
stack from a buffer that `ScanCache` keeps for the whole document, instead of
starting on `alloca` and copying it to a fresh heap block at the end of each
search. All global symbols carry an `oxl_` prefix, so the copy links next to
the `onig` crate; the transformers' regexes use the same bindings, and the
`onig` and `onig_sys` dependencies are gone.

The cache keeps the size of its buffer while a search borrows it: the
matcher sees the buffer as a whole number of stack entries after the
pointer table, which rounds its size down, and regexes with more capture
pointers would otherwise grow it again with `realloc` (5% of searches,
3% of all instructions on Rust).

Instructions per `code_to_html` call, same setup as the previous section:

| Input | Bytes | Before | After | Change |
| --- | ---: | ---: | ---: | ---: |
| Rust (oxlight sources) | 40,000 | 221.4 M | 199.3 M | -10.0% |
| TypeScript sample ×40 | 23,080 | 461.4 M | 437.8 M | -5.1% |
| JavaScript (fixture scripts) | 18,172 | 361.5 M | 348.3 M | -3.7% |
| JSON sample ×40 | 8,840 | 22.8 M | 18.6 M | -18.6% |
| Python sample ×30 | 14,940 | 158.6 M | 136.0 M | -14.2% |
| PHP sample ×30 | 27,720 | 449.5 M | 412.4 M | -8.3% |
| Markdown sample ×30 | 8,730 | 64.8 M | 60.3 M | -6.9% |

Wall clock for the 201 KB Rust file, median of five alternating runs:
123.5 ms before, 117.0 ms after (the host was faster than for the previous
section).

## Themes on threads, buffers and hashing (2026-12-08)

Each idea from the list (reuse buffers, preallocate, borrow instead of
copying, walk data in storage order, fewer indirections, hot/cold fields,
threads) was measured on its own:

- **Threads.** With several themes (`themes`, as oxmark uses for light and
  dark), Shiki and oxlight tokenize the code once per theme. The passes are
  independent, so from 8 KB of code and with more than one CPU, each extra
  theme now runs on its own scoped thread, up to one per CPU. The tokens are
  the same as the serial passes (a unit test compares both).
- **Hashing.** The per-line scanner caches were looked up with SipHash on
  every search. Their keys are a scanner address and a length that oxlight
  sets, not the input, so they now use FxHash's multiply-rotate step.
- **Measured and dropped.** Tokenizing spends about 70% of its instructions
  in Oniguruma. Allocations made while tokenizing (scope stacks, capture
  lists) are about 1%, and the per-search setup in C (region reset, match
  parameters) about 4%, which no buffer reuse can remove without more
  patching of Oniguruma.

Wall clock, two themes (`github-light`, `github-dark`), median of nine runs,
4 CPUs:

| Input | Bytes | Before | After |
| --- | ---: | ---: | ---: |
| Rust (oxlight sources) | 201,483 | 234.6 ms | 127.9 ms |
| Rust (oxlight sources) | 40,000 | 42.1 ms | 24.2 ms |
| TypeScript sample ×40 | 23,080 | 82.8 ms | 45.0 ms |
| JSON sample ×40 | 8,840 | 2.9 ms | 2.6 ms |

Instructions per call with one theme (hashing only): Rust -0.7%, Python
-0.2%, JSON -3.0%.

## One pass for all themes (2026-12-11)

With several themes, the grammar was run once per theme. Which rules match
and the state stack do not depend on the theme; only the token attributes
(foreground, font style) do, and those come from the scope path. Each scope
stack node now carries the attributes of every theme, computed when the node
is pushed, and the line is tokenized once. Each theme then merges the tokens
it styles alike, exactly as its own pass would have, so every theme keeps its
own token boundaries before `syncThemesTokenization` re-aligns them. The
threaded per-theme path is gone.

Measured on `code.md` (290 KB of TypeScript in fenced blocks), `github-light`
and `github-dark`, instructions per iteration from callgrind
((Ir with 3 iterations − Ir with 1) / 2), and wall clock with `taskset -c 0`
(median of five alternating runs of 15 iterations):

| Themes | Ir before | Ir after | Change | Wall before | Wall after |
| --- | ---: | ---: | ---: | ---: | ---: |
| One | 1,758 M | 1,760 M | +0.1% | 126.0 ms | 128.1 ms |
| Two | 3,603 M | 1,915 M | −46.9% | 256.2 ms | 144.1 ms |

Two themes now cost 1.09× one theme. Without `taskset` (4 CPUs), the old
threaded path took 206 ms and the single pass 144 ms. HTML and tokens are
byte-identical on 3,709 files (READMEs, fenced blocks and source files in
dozens of languages) with one to four themes, `include_scopes`, color
replacements, whitespace and same-style merges.

## Before and after the 2026-12-08 optimizations

The same tools on the revision before the day's pull requests (`96672d3`,
before #23) and after them (`8a789c8`, #26), alternated, with
`scripts/comparison/src/main.rs` from `main` copied into a worktree of the
old revision so both builds run the same driver:

```sh
git worktree add --detach ../oxlight-before 96672d3
cp scripts/comparison/src/main.rs ../oxlight-before/scripts/comparison/src/
(cd ../oxlight-before/scripts/comparison && cargo run --release -- <file> rust rs [dual])
(cd scripts/comparison && cargo run --release -- <file> rust rs [dual])
```

Best of 15 runs, two alternated sessions averaged, same inputs and machine as
the comparison above. Instruction counts come from callgrind on a driver that
renders the file once or three times, with `tokenize_time_limit = None`
(oxmark's `scripts/stack_comparison` has that driver and its method).

| Input | Before | After | Wall clock | Instructions |
| --- | ---: | ---: | ---: | ---: |
| Rust, one theme | 133.4 ms | 118.0 ms | −12% | −21.8% |
| Rust, two themes | 284.9 ms | 134.2 ms | ×2.12 | threads |
| JSON, one theme | 66.7 ms | 58.1 ms | −13% | −16.8% |
| JavaScript, one theme | 100.1 ms | 84.0 ms | −16% | −12.5% |

The HTML is byte-for-byte identical before and after. Against Shiki, oxlight
went from 2.1× to 2.3× on Rust, from 1.9× to 4.1× on Rust with two themes,
from 2.2× to 2.6× on JSON, and from 0.97× (slower) to 1.15× on JavaScript.

## ferroni's scanner (2026-12-11)

oxlight now runs on [ferroni](https://crates.io/crates/ferroni) 2.9, a pure
Rust, line-by-line port of Oniguruma 6.9, instead of the vendored C
Oniguruma. The earlier sections describe the C engine and its patches, which
are gone with it (`oniguruma/`, `build.rs`, the C compiler requirement).

Each compiled rule (a `ScannerSet` variant) owns a `regex::Scanner` that
hands all its patterns to one `ferroni::Scanner`:

- ferroni compiles the patterns once and builds a multi-pattern DFA
  prefilter over them (regex-automata), so most start positions are skipped
  without running the backtracking matcher.
- `find_next_match_with_id` caches each pattern's last match per line id;
  oxlight gives every tokenized line a process-unique id
  (`regex::next_text_id`), so the cache never mixes two lines.
- `ferroni::Scanner` needs `&mut self`. A rule keeps a pool of scanners; a
  line borrows one and returns it when its scan cache drops, so threads that
  tokenize the same grammar never search under a shared lock.
- A grammar shares one `ScannerPatternCache` among its rules, so a pattern
  that appears in several rules is parsed once.
- The prefilter of #34 still runs first: a rule none of whose patterns can
  match the line is skipped without touching ferroni, and a rule made of one
  literal uses `str::find`.
- A pattern ferroni cannot compile is replaced by `(?!)`, so it never
  matches, as before.

The transformers' single regexes (`src/onig.rs`) use `ferroni::Regex`.

Measured on 2026-12-11 against `3caaef4` (Oniguruma with #33 to #35), same
container, Rust 1.97, with `scripts/comparison` built in a worktree of each
revision on the inputs of [the comparison](#comparison-with-shiki-and-syntect)
(the Rust input is now 267 KB). Best of 15 runs, two alternated sessions
averaged:

| Input | Oniguruma | ferroni | Change | Shiki 4.6 |
| --- | ---: | ---: | ---: | ---: |
| Rust, one theme | 82.8 ms | 42.4 ms | ×2.0 | 371 ms |
| Rust, two themes | 108.4 ms | 59.9 ms | ×1.8 | 780 ms |
| JSON, one theme | 67.0 ms | 31.9 ms | ×2.1 | 163 ms |
| JavaScript, one theme | 69.8 ms | 15.1 ms | ×4.6 | 103 ms |

On a corpus of 200 files in 17 languages (2.5 MB, bundled grammars, one
theme, 4 threads), a first pass that also compiles the grammars went from
4.50 s to 1.45 s and a warm pass from 3.24 s to 0.50 s, with the same hash of
all the HTML. Per language, warm: JavaScript 1113 → 56 ms, CSS 523 → 20 ms,
TypeScript 104 → 53 ms, Rust 124 → 46 ms.

Before this change, a study plugged ferroni into the old per-pattern loop and
compared it with Oniguruma on 5.2 million searches of that corpus: no
divergence. In WebAssembly (oxmark-js), the same corpus went from 2.48 s to
0.21 s warm. Compiling a rule now costs more than with Oniguruma, mostly to
build the prefilter automata; on that corpus the first pass is still three
times faster.
