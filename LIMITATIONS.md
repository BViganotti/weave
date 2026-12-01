# Limitations

Weave v1 is a local incremental computation workbench. The following are
deliberate boundaries or known gaps, not hidden failures.

## Computation model

* **No user-defined closures.** Recipes are a fixed data enum. Extending them is
  a source change. There is no plugin, dynamic library or script recipe.
* **No maps or structs.** Values are int, float, bool, string, blob and list.
* **Floats are finite and compare by bits.** NaN is rejected; `0.0` and `-0.0`
  are distinct. Mixed int/float comparisons use f64 and can lose precision above
  2^53.
* **Declared cycles are rejected even if latent.** A `select` that could never
  reach a cyclic branch still cannot be declared. This is conservative.
* **Invariant closure is eager.** The dirty set is the observed closure before a
  transaction. A dynamic branch flip may visit a node that is no longer read.
  This is conservative and documented in semantics.md.
* **Values must be equal to stop propagation.** Downstream nodes are still
  visited when an upstream recompute is unchanged; only revisions and value
  changes stop. The `unchanged` report records this.
* **Integer arithmetic is checked.** Overflow is an error, not a wrap. There is
  no arbitrary-precision integer type.

## Persistence and concurrency

* **Only values are cached.** Graph topology, labels, queries, observers and
  transaction history are not persisted. Cache entries are disposable.
* **One cache writer.** Atomic rename prevents torn files, but multiple
  processes sharing one cache directory do not coordinate LRU metadata or
  eviction. Use separate dirs or memory caches.
* **Single-threaded engine.** The Studio serializes all access behind one mutex.
  There is no parallel evaluation, work stealing or background recomputation.
* **Clone-per-commit.** Commits clone the graph for atomic rollback. This can
  double peak graph memory and makes fixed costs significant at small graph
  sizes. The bound is 64 MiB of values per graph plus the clone and last report.
* **No crash recovery of a graph.** A killed process loses in-memory graph state
  unless a host reconstructs it; the cache survives. Weave is not a database.

## Studio and platform

* **Browser automation is Chromium/Playwright only.** The Rust server tests are
  platform-neutral, but the checked-in browser scenario was run with the locally
  installed Playwright Chromium. Other engines are expected to work but are not
  in the verified matrix.
* **Playwright is a development dependency.** It is not shipped and the product
  has no runtime network access. `tests/browser/run.sh` reuses an installed
  package; if none is present it exits with instructions.
* **No TLS and no multi-user mode.** The server is loopback-only, one token, one
  process, one trusted user. See security.md.
* **Token in the launch URL.** It can appear in shell history or screenshots.
  It is per-process and short-lived by design. `WEAVE_TOKEN` is intended for
  scripted tests.
* **SSE reconnect loses intermediate events.** The UI refetches complete state on
  reconnect; observer queues are per watcher and bounded. There is no durable
  event log.
* **Cache warm is not always faster.** At small sizes, key hashing and decoding
  can cost more than recomputation. The benchmark records this honestly.

## Verification boundaries

* **No external oracle.** Full rebuilds use the same executor. The acceptance
  suite adds invariants, closure counts, independent reference engines, golden
  executor tests and fuzz campaigns. It does not compare against a second
  language implementation.
* **No CI.** The project intentionally contains no `.github/workflows`. Every
  verification command is local and documented.
* **Coverage is line coverage.** It does not prove semantic correctness; the
  acceptance and fuzz suites are the primary evidence.
* **Fuzzing is deterministic and bounded.** It is not coverage-guided libFuzzer.
  It cannot claim exhaustive exploration.
* **Benchmarks are single-machine snapshots.** They are not performance
  guarantees or cross-machine comparisons.
* **Malformed HTTP campaign is finite.** The parser is bounded and has a corpus
  of invalid cases, but the project does not claim formal verification.

## Product scope

* Not a database, CRDT, build system process runner, crash analyzer or
  observability backend.
* Not distributed, multi-tenant or collaborative.
* No CLI-only workflow. Examples, benchmarks and fuzz are development targets,
  not the product surface.

## Known cosmetic gaps

* The graph initial view fits the whole graph; very large graphs require zooming.
* The cache ledger shows content keys, not a reverse map to node labels. A key
  is intentionally graph-independent, so there is no single label to show.
* The timeline retains summaries for the last 64 events; the full last report is
  retained. Older details are not persisted.
* The UI is tested for console errors and the main flows, not full WCAG
  conformance.

If a boundary blocks a use case, the sound fallback is to model the computation
with the existing recipes and explicit nodes, or to extend the data model with
tests and a cache format bump.
