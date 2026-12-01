# Testing and verification

Weave has no external test oracle. Correctness is checked against independent
full rebuilds of the same final graph, internal invariants, deterministic traces,
property tests and malformed-input campaigns.

## Commands

```sh
cargo test
cargo test --release
cargo run -p weave-examples --example spreadsheet
cargo run --release -p weave-fuzz
cargo run --release -p weave-bench
tests/browser/run.sh
make check
```

`make check` runs formatting, clippy with warnings denied, tests and a
warnings-denied release build.

## Test layers

| Layer | What it covers |
|---|---|
| unit tests | values, codec, graph invariants, transactions, executor recipes, cache format, JSON, HTTP parsing, demo scenarios, session actions |
| random DAG acceptance | 1,000 generated DAGs; every commit compared against the observed closure and a fresh full rebuild |
| robustness acceptance | 1,000 malformed graph edits and 1,000 mutated JSON documents, plus 1,000 codec payloads, all panic-isolated |
| cache acceptance | restart, corruption rejection, partial corruption, eviction bounds, cross-graph content keys |
| deterministic traces | replayed histories produce identical trace hashes; traces are cache-independent |
| HTTP integration | real loopback sockets, auth, cookies, Host/Origin checks, limits, commits, queries, cache, reset, SSE |
| browser | Playwright drives the dashboard, graph, cache, queries, audits, scenario switch and console-error check |
| fuzz | deterministic JSON/codec/graph targets with seed reporting |
| benchmark | chain, fan-out, dynamic, full rebuild and cache-warm timings |

The property test is deterministic: a failure prints the seed and the exact
random DAG can be regenerated. The fuzzer is separate and reports a reproduction
seed.

## The full-rebuild reference

For each random DAG, the test:

1. evaluates the fresh graph;
2. applies eight random edits (including boolean conditions, so dynamic edges
   change);
3. checks `dirty` equals the observed closure and `recomputed` equals that
   closure minus inputs;
4. checks that a brand-new engine over the final graph produces identical values
   and observed edges.

Because the reference engine uses the same executor but a different schedule and
no cache, this catches stale values, missed invalidation, over-invalidation and
bad dependency bookkeeping. Executor semantics are separately covered by unit
tests for every recipe and error class.

## Malformed-input campaign

The graph campaign cycles through 20 failure classes: unknown ids, computed
assignment, arity errors, duplicate labels/inputs, self-inputs, cycles, removal
of referenced nodes, non-finite floats, oversized strings/lists/values, oversized
labels and transaction counts, invalid recipes and more. A failure must:

* return an error (never commit);
* leave the generation unchanged;
* preserve graph invariants;
* not panic.

The JSON campaign mutates a corpus with bit flips, insertions, deletions,
truncations, splices and deep nesting. Any accepted document must re-serialize
and reparse to the same value; API value/transaction parsers run behind
`catch_unwind`.

## Browser test

`tests/browser/studio.spec.js` starts the real server with
`playwright.config.js` on port 8799 with a fixed test token and memory cache. It
asserts:

* initial spreadsheet values and live connection;
* editing A1 recomputes the dependent path and leaves Row 2 untouched;
* returning to a previous value produces cache hits;
* graph node/edge counts, latent edges, affected closure and inspector content;
* cache integrity verification;
* live query cards and audit rebuild being cache-served;
* scenario switch to metrics and its dynamic status;
* help dialog;
* zero console errors.

The runner in `tests/browser/run.sh` locates an already installed Playwright and
sets `NODE_PATH`; it never downloads anything.

## Benchmark policy

Benchmarks use `std::time::Instant`, include warmups and report mean/min/max.
They are machine-specific and are not used as correctness gates. The trace hash
excludes wall-clock time so determinism does not depend on benchmark noise.

## Coverage

Coverage is measured locally with `cargo llvm-cov --workspace --summary-only`.
The exact figure from the final run is in `FINAL_REPORT.md`. Coverage is one
signal, not the goal: the acceptance suite exercises behavior that line coverage
alone would not establish.

## What is intentionally not tested

* A distributed cache or multiple concurrent writers (unsupported).
* Browser engines other than the Playwright Chromium available locally.
* Cross-platform browser automation (the Rust server tests are platform-neutral).
* Adversarial same-user tampering (out of scope; see security.md).
