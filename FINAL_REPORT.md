# Final report

Weave v0.1.0 is implemented as a Rust-standard-library-only workspace: an
incremental computation engine with typed nodes, dynamic observed dependencies,
atomic transactions, a checksummed persistent content cache, deterministic
traces, incremental queries, observers, and a loopback browser Studio with
embedded original assets.

Repository: https://github.com/BViganotti/weave (public, branch `master`).
Live verification was performed locally; the repository is pushed.

## Completion status

| Definition of Done | Result |
|---|---|
| `cargo build --release` zero warnings | **Pass** (`RUSTFLAGS="-D warnings"`) |
| `cargo test` and `cargo test --release` | **Pass**, 236 test cases |
| PLAN acceptance tests | **Pass** (details below) |
| 1,000 malformed inputs fail cleanly | **Pass**, panic-isolated |
| Browser Studio demo via Playwright | **Pass**, 1 browser scenario, zero console errors |
| README, docs, CHANGELOG, LICENSE, LIMITATIONS, FINAL_REPORT | **Present** |
| FINAL_REPORT lists LOC, commits, tests, coverage, benchmarks, gaps | **This file** |
| Committed and pushed | **Pushed to public `BViganotti/weave`** |
| No external crate, no CI, no CLI-only product | **Pass**; workspace path deps only, no `.github/workflows`, Studio is the product |

At final verification the history has **102 commits** (this report is the 102nd).
Every commit was kept buildable and tested during development. The final tree is
clean.

## Lines of code

Counted with `find` over source extensions (`.rs`, `.js`, `.css`, `.html`) and
`wc -l`.

| Area | LOC |
|---|---:|
| `weave-core` | 2,792 |
| `weave-cache` | 1,574 |
| `weave-sched` | 2,359 |
| `weave-query` | 989 |
| `weave-studio` | 4,623 |
| Studio assets (HTML/CSS/JS) | 2,261 |
| **Production total** | **14,598** |
| Acceptance tests | 1,540 |
| Fuzz harness | 744 |
| Benchmarks | 368 |
| Examples | 378 |
| **All code** | **17,628** |

Production-plus-assets code is inside the 12–15k target. Including all test,
fuzz, benchmark and example harnesses the repository is 17,628 code lines, about
2.6k over the plan’s upper target. That excess is acceptance and fuzz coverage
plus the embedded UI, not generated boilerplate or filler. Markdown docs add
another ~2.5k lines and are not counted above.

## Tests and acceptance evidence

`cargo test` and `cargo test --release` pass: **236 test cases across 35 targets**.

* **1,000 random DAGs** (`tests/tests/random_dags.rs`): every one of eight edits
  per graph asserts `dirty` equals the observed closure and `recomputed` equals
  that closure minus const inputs (no cache), then a fresh reference engine over
  the final graph is fully rebuilt. Values and observed deps must match and the
  rebuild must report zero changes. Boolean edits flip dynamic select branches.
* **60 replayed histories** check cache-independent deterministic trace hashes.
* **1,000 malformed graph edits** and **1,000 mutated JSON documents** run under
  `catch_unwind`; every graph error must preserve generation and invariants.
  Another **1,000 random codec payloads** are decoded under panic isolation.
* **All 32 recipes** are golden-checked through real transactions, including
  short-circuit read plans and observed-edge assertions.
* **Persistent cache**: restart, full checksum corruption, key/header
  corruption, truncation, partial corruption, eviction bounds, cross-graph keys,
  single-entry removal and integrity scans.
* **HTTP**: real sockets for auth matrix, cookies, Host/Origin rejection,
  token/query/cookie forms, chunked-body rejection, header bounds, path
  traversal, methods, CSP/security headers, DOT export, cache removal, SSE.
* **Browser**: Playwright drives dashboard edits, closure checks, cache hits,
  graph counts/latent edges/filtering/inspector, cache verify/remove, queries,
  audit rebuild, state download, scenario switch and help; it asserts no console
  errors.

### Fuzzing

Deterministic harness (no libFuzzer/cargo-fuzz), seed-reporting:

```
json   cases=20000 accepted=3117 rejected=16883 checks=20000 panics=0
codec  cases=20000 accepted=19999 rejected=20001 checks=20000 panics=0
graph  cases=20000 accepted=85 rejected=19915 checks=20000 panics=0
total  cases=60000 accepted=23201 rejected=56799 checks=60000 panics=0
```

The campaign found one real bug: JSON integral floats above 1e16 serialized
without a decimal point and reparsed as integers. It was fixed with a regression
test and the same seed/campaign now passes.

### Browser

`tests/browser/run.sh` ran the real Rust server with a fixed test token and
memory cache on loopback. Playwright result: **1 passed**. A separate manual
Chrome session through the local browser relay also verified editing, graph
interaction, cache view, queries, audit and scenario switching.

### Coverage

`cargo llvm-cov --workspace --summary-only` final run:

* **83.88% lines** (8,546 lines, 1,378 missed)
* **81.40% functions**
* **84.95% regions**

Zero-coverage rows are the Studio/fuzz process entry points and the benchmark
binary, which are exercised manually rather than from `cargo test`. Per-module
numbers and caveats are in `docs/coverage.md`.

## Benchmarks

Real local run, generated by `cargo run --release -p weave-bench -- --write`.
Environment: macOS/aarch64, release profile. Full file: `bench/RESULTS.md`.

| scenario | nodes | runs | mean µs | min µs | max µs | served |
|---|---:|---:|---:|---:|---:|---:|
| chain edit (root) | 65 | 101 | 340.1 | 47.0 | 3,237.0 | 64 |
| chain edit (root) | 513 | 101 | 2,113.3 | 500.3 | 7,602.8 | 512 |
| chain edit (root) | 2,049 | 31 | 7,613.9 | 1,954.7 | 8,380.5 | 2,048 |
| star edit (fan-out) | 513 | 51 | 1,236.9 | 498.3 | 1,401.2 | 256 |
| dynamic selects | 257 | 51 | 988.6 | 293.0 | 1,060.3 | 255 |
| full rebuild | 513 | 21 | 1,057.3 | 1,041.0 | 1,078.3 | 512 |
| cache-warm rebuild | 513 | 51 | 1,193.6 | 1,156.9 | 1,392.6 | 256 |

These are wall-clock measurements, not targets. They include clone-and-swap
transactions and deterministic trace hashing; timing is excluded from traces.
Cache warm is not always faster at small sizes, and the benchmark reports that
rather than hiding it.

## Architecture delivered

* `weave-core` — values, canonical codec, graph/node/transaction invariants,
  limits, label index, declared/observed edges, aggregate value budget.
* `weave-cache` — SHA-256, content keys, self-validating persistent entries,
  atomic writes, corruption quarantine, integrity scan, LRU eviction, memory and
  disk backends.
* `weave-sched` — read plans, pure executor, dirty planning, cycle diagnostics,
  atomic commit, cache-aware evaluation, deterministic traces, reports, audit
  rebuilds, bounded history.
* `weave-query` — live aggregations with change gating, error clearing, and
  bounded observers with drop accounting.
* `weave-studio` — session, demo scenarios, strict JSON, HTTP/SSE server with
  random token/cookie/Host/Origin/CSP hardening, graph export, cache removal,
  embedded UI.
* Harnesses — examples, acceptance suite, deterministic fuzzer, benchmarks,
  Playwright, scripts and Makefile gates.

## Gaps and known limitations

Documented in detail in `LIMITATIONS.md`, `docs/security.md` and `docs/design.md`:

* Production+test code is above the plan’s 15k upper target when all harnesses
  are counted (17,628); production plus UI alone is 14,598.
* No user-defined closures; recipes are a fixed, hashable data enum.
* No maps/structs, no arbitrary precision, finite float only, bitwise float
  equality, mixed precision above 2^53.
* Declared cycles are rejected even if latent; eager observed-closure
  invalidation can visit one extra node after a dynamic branch flip.
* Clone-per-commit doubles peak graph memory (bounded at 64 MiB of values).
* Cache safety assumes one writer; no multi-process LRU coordination.
* Studio is loopback-only, single-user, no TLS; token can appear in a launch URL.
* Browser automation verified on Chromium/Playwright only; Playwright is a
  development dependency and is not shipped.
* Coverage is line coverage with manual-gate gaps at entry points; it is not
  formal verification.
* Fuzzing is deterministic, not coverage-guided or exhaustive; benchmarks are
  single-machine snapshots.
* No CI by explicit requirement; the local release checklist replaces it.

## Verification commands

```sh
cargo fmt --all -- --check
RUSTFLAGS="-D warnings" cargo clippy --workspace --all-targets -- -D warnings
cargo test
cargo test --release
RUSTFLAGS="-D warnings" cargo build --release
cargo run --release -p weave-fuzz -- --iterations 20000
cargo run --release -p weave-bench -- --write
tests/browser/run.sh
cargo llvm-cov --workspace --summary-only
```

All listed commands completed successfully for this report. No cache results,
minimality counts, coverage numbers or benchmarks were fabricated; the JSON
round-trip bug above is one example of the tests doing their job.
