# Weave

Weave is an incremental computation engine with a visible dependency graph.
It is a local developer workbench: typed nodes, dynamic dependencies,
transactions, a content-addressed persistent cache, minimal recomputation,
observers and a browser Studio that shows exactly what changed and why.

Weave is not a database, a CRDT, a build system, a crash analyzer or an
observability product. It is a small, sound engine and a window into it.

## Quick start

```sh
cargo run --release -p weave-studio
```

The launcher binds to `127.0.0.1` on a random port, prints the one-time URL,
and opens it in your browser. The URL contains a random local auth token; the
server refuses all API requests without it. Nothing is exposed off-host.

```sh
cargo test                     # unit, property, golden and acceptance tests
cargo test --release
cargo run -p weave-examples --example spreadsheet
make bench                     # honest, locally measured benchmarks
make fuzz                      # deterministic fuzzing, no external crates
make browser                   # Playwright scenario, if installed locally
make check                     # fmt + clippy + test + warning-free release build
```

## What is in the box

| Crate | Responsibility |
|---|---|
| `weave-core` | typed values, recipes, graph invariants, transactions |
| `weave-cache` | SHA-256, content-addressed store, integrity, LRU eviction |
| `weave-sched` | dirty planning, cycle guards, evaluation, engine reports |
| `weave-query` | live incremental queries and bounded observers |
| `weave-studio` | loopback HTTP/SSE server and embedded workbench |

The engine is a library first. The Studio is a client of the same public API
used by the tests, the examples and the fuzz harness. There is no external
oracle: acceptance tests compare incremental runs against a full rebuild of the
same final graph and check that recomputation is exactly the affected closure.

## The model in one minute

* A **node** has a unique label, a pure **recipe** and declared **inputs**.
* Recipes are data (`add`, `sum`, `select`, `concat`, …); they cannot have side
  effects. `const` nodes are editable inputs.
* On evaluation a node records the inputs it actually read. Those are its
  **observed dependencies**. `select`, `and` and `or` short-circuit, so their
  edges are genuinely dynamic.
* A **transaction** is an atomic list of graph edits. The engine validates
  arity, ids and cycles, recomputes the affected closure in deterministic
  topological order and rolls back the complete transaction on any error.
* Values are cached by a content key covering the recipe and the values it
  reads. Corrupt cache entries are rejected, never trusted.
* **Queries** aggregate nodes incrementally. **Observers** receive bounded
  change queues. The Studio streams the same reports over SSE.

## Repository map

```
crates/           engine crates and the Studio binary
examples/         runnable headless examples
tests/            acceptance suite and Playwright scenario
fuzz/             deterministic parser/graph fuzzer
bench/            benchmark harness
assets/           original HTML/CSS/JS compiled into the binary
docs/             semantics, recipes, cache format, Studio, security, testing
scripts/          local verification and launcher entry points
```

## Quality bar

* Rust stable, standard library only, no unsafe code, no external assets.
* Every parser has hard limits on bytes, nodes, depth and time.
* No panics on malformed input: malformed transactions and payloads return
  typed errors.
* Deterministic evaluation and trace hashes.
* Zero-warning release build; `make check` runs the whole gate.

## Documentation

* [Semantics](docs/semantics.md) — transactions, closure, minimality, determinism.
* [Recipes](docs/recipes.md) — every operation, read plan and error.
* [Cache format](docs/cache-format.md) — keys, entry bytes, integrity, eviction.
* [Studio](docs/studio.md) — launch, views, shortcuts, HTTP/SSE API.
* [Security](docs/security.md) — loopback threat model and hardening.
* [Testing](docs/testing.md) — acceptance matrix, fuzzing, browser, coverage.
* [Performance](docs/performance.md) — benchmark methodology and recorded results.
* [Design](docs/design.md) — tradeoffs and deliberate boundaries.
* [Limits](docs/limits.md) — every hard bound.
* [Verification map](docs/verification-map.md) — Definition of Done to evidence.
* [Limitations](LIMITATIONS.md) — gaps and sound fallbacks.

See `PLAN.md`, `REQUIREMENTS.md` and `FINAL_REPORT.md` for the full acceptance
story, measured results and known gaps.

## License

MIT. See [LICENSE](LICENSE).
