# Performance

Weave is optimized for correctness and auditable recomputation, not for beating
specialized incremental engines. The benchmark crate measures the real engine on
the same machine, in release mode, with warmups.

```sh
cargo run --release -p weave-bench
cargo run --release -p weave-bench -- --write
```

The current recorded run is in [bench/RESULTS.md](../bench/RESULTS.md). It was
produced on macOS/aarch64 with the release profile. It is a snapshot, not a
promise.

## What dominates a commit

For every commit the engine:

1. clones the graph (nodes, values, edges, labels) for atomic rollback;
2. applies transaction ops;
3. computes the observed closure;
4. topologically sorts the declared graph;
5. evaluates affected computed nodes in order;
6. hashes affected values and the transaction into a deterministic trace;
7. verifies invariants and swaps.

The clone and trace are O(graph) and O(affected values) even when one cell
changes. Evaluation is O(computed closure), which is the part that demonstrates
minimality. This is a conscious trade: clone-and-swap gives exact rollback with a
small correctness surface.

Cache lookup adds SHA-256 over the recipe key and canonical values, a read (from
memory or disk), checksum verification and value decode. At small graph sizes the
cache can be slower than recomputation; it pays off when values are expensive or
a session is restarted. The warm-cache benchmark measures the cache path itself,
not a claim that caching always wins.

## Reading the table

* `chain edit` edits the first input of a linear chain, so the entire computed
  chain is in the closure. It demonstrates scaling with affected work.
* `star edit` invalidates 256 independent branches from one input.
* `dynamic selects` edits an input behind 64 short-circuiting selects. Only the
  observed branches and their joins are served.
* `full rebuild` evaluates all 512 computed nodes in a 513-node chain with no
  cache.
* `cache-warm rebuild` marks the graph dirty and serves every computed node from
  the content cache. `served` counts cache hits.

The 65-node chain has high relative variance because fixed costs (clone, trace,
allocation) dominate. Min/mean/max are shown rather than a single number.

## Memory

* Graph values are bounded at 64 MiB; a commit temporarily clones them, so peak
  graph memory can approach twice that bound plus the report.
* The last full report holds old and new values for changed nodes. History holds
  compact summaries only.
* Cache entries are bounded by count and bytes (default 512 / 64 MiB); entry
  payloads are bounded at 4 MiB.
* Observer queues are bounded per watcher; overflow drops the oldest event and
  increments a counter.

## Determinism vs speed

Trace hashing deliberately includes canonical value encodings and observed edges,
not timings. Two runs with different cache states produce the same trace for the
same semantic history. This costs hashing time and saves an entire class of
“nondeterministic incremental system” bugs.

## Known limits of these measurements

* Single process, single thread, no concurrent clients.
* Graphs fit in memory; persistence is only the value cache.
* No statistical confidence intervals; sample means and extremes are reported
  as measured.
* Other system load affects wall-clock numbers. Compare only runs of the same
  binary/profile on the same machine.
* The fuzzer and tests are correctness work; they are not microbenchmarks.
