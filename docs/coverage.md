# Coverage

Measured locally with:

```sh
cargo llvm-cov --workspace --summary-only
```

Final run: **83.85% of lines** and **81.38% of functions** across the workspace
(8,524 lines, 1,377 missed). Regions: 84.91%.

## Where the coverage lives

| Area | Line coverage |
|---|---:|
| `weave-core` node/transaction/codec | 81–99% |
| `weave-core` graph/value | 75–81% |
| `weave-cache` hash/evict/store | 84–95% |
| `weave-sched` engine/dirty/cycle | 90–95% |
| `weave-sched` executor | 80% |
| `weave-query` queries/observers | 95–97% |
| `weave-studio` API/session/demo/json | 85–96% |
| `weave-studio` server | 81% |
| `fuzz` targets | 69–100% |

The zero-coverage rows in the raw report are process entry points
(`weave-studio/src/main.rs`, `weave-fuzz/src/main.rs`) and the benchmark binary.
They are exercised manually (the Studio through Playwright and the local
launcher; the fuzzer through its CLI; the benchmark by running it), but the
instrumented `cargo test` run does not launch them. This is stated rather than
hidden.

## Interpretation

Line coverage is not a correctness claim. The important evidence is behavioral:

* 1,000 random DAGs checked against full rebuilds and exact closure counts;
* 1,000 malformed graph edits and 1,000 mutated JSON documents, panic-isolated;
* cache restart, corruption, partial corruption, eviction and cross-graph keys;
* deterministic trace replay with and without cache hits;
* golden results for all 32 recipes;
* real loopback HTTP/SSE and a Playwright browser scenario.

Uncovered lines are concentrated in defensive error branches (I/O failures,
poisoned locks, malformed header combinations, impossible internal corruption)
and CLI argument paths. Some can be covered, but doing so would not add much
semantic confidence and would grow the test surface beyond the project's LOC
budget.

## Reproduce

```sh
cargo llvm-cov --workspace --summary-only
# or, for line-by-line HTML:
cargo llvm-cov --workspace --html
```

The exact number varies slightly with the test toolchain and platform. Record a
new run in `FINAL_REPORT.md` when making material test changes.
