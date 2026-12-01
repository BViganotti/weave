# Weave — Implementation Plan

Status: ready for one-shot implementation.

## Mission

Weave is an incremental computation engine with a visible dependency graph:
typed nodes, dynamic dependencies, transactional updates, persistent cache,
minimal recomputation, observers and a browser workbench. It is a developer tool,
not a build-system CLI.

No database, no CRDT, no crash analysis, no observability.

## Product shape

- `weave-core`: nodes, values, dynamic dependency edges, transactions.
- `weave-cache`: content-addressed persistent cache, integrity, eviction.
- `weave-sched`: change propagation, dirty tracking, recompute scheduling.
- `weave-query`: incremental queries and observers.
- `weave-studio`: local loopback HTTP/SSE Studio with embedded assets.
- `examples/`: dashboards, spreadsheets, dataflow demos.
- `tests/`, `fuzz/`, `bench/`.

The user-facing product is the Studio and the library. A CLI may exist only for
tests, benchmarks and cache inspection.

## Scope

### In v1
- Typed nodes: int, float, bool, string, blob, list.
- Dynamic dependency edges and graph mutation.
- Transactional updates and change propagation.
- Content-addressed cache with persistence, integrity checks, eviction.
- Dirty tracking, minimal recompute, cycle detection.
- Observers and incremental queries.
- Browser graph: values, dependencies, cache hits, invalidation path.
- Deterministic evaluation and trace hashes.
- Demo: a live dashboard/spreadsheet where editing one cell recomputes only the
  affected subgraph.

### Out of v1
- Distributed computation, multi-user CRDT, build-system process execution.
- External build tools or databases.
- Crash analysis, observability.

## Architecture

```
weave/
  Cargo.toml
  crates/
    weave-core/
      src/node.rs
      src/graph.rs
      src/value.rs
      src/transaction.rs
    weave-cache/
      src/store.rs
      src/hash.rs
      src/evict.rs
    weave-sched/
      src/dirty.rs
      src/cycle.rs
      src/executor.rs
    weave-query/
      src/query.rs
      src/observe.rs
    weave-studio/
      src/server.rs
      src/json.rs
      src/assets.rs
  assets/
  examples/
  tests/ fuzz/ bench/
```

Rust std only. Own JSON, HTTP/SSE, hash and UI assets.

## LOC budget (target 12–15k)

| Module | LOC |
|---|---:|
| Graph/nodes/values | 2,000 |
| Transactions/propagation | 2,000 |
| Cache/persistence | 1,800 |
| Scheduler/cycles | 1,400 |
| Queries/observers | 1,200 |
| Studio server/API | 1,200 |
| UI graph/dashboard | 2,200 |
| Tests/fuzz/bench | 1,600 |

## Milestones and commit ranges

### P0 Scaffold (commits 1–8)
Cargo workspace, test harness, README, LICENSE, Makefile, no CI, no crates.

### P1 Graph and values (commits 9–20)
Nodes → values → dependency edges → dynamic mutation → graph invariants.

### P2 Transactions and propagation (commits 21–34)
Transactions → dirty tracking → topological recompute → cycle detection →
deterministic order.

### P3 Cache (commits 35–46)
Content hashing → store → persistence → integrity → eviction → corruption tests.

### P4 Queries and observers (commits 47–58)
Incremental queries → observers → invalidation → change streams.

### P5 Studio (commits 59–72)
HTTP/JSON/SSE → embedded assets → graph view → value inspector → cache ledger →
invalidation path → dashboard demo.

### P6 Hardening (commits 73–88)
1,000 random DAGs → full-rebuild equality → minimality → malformed graphs → docs
→ FINAL_REPORT.

## Testing

- 1,000 random DAGs: incremental result equals full rebuild.
- Recompute count equals the dependency closure (no over/under-invalidation).
- Cycles and self-dependencies detected, never hung.
- Persistent cache survives restart; corrupt entries rejected.
- 1,000 malformed graphs fail cleanly.
- Deterministic evaluation trace hashes.
- Studio Playwright: edit a node, inspect invalidation.

## Acceptance criteria

- Build zero warnings; tests pass.
- Full-rebuild equality and minimality pass.
- Cycle and cache integrity pass.
- Studio runs the full flow.
- No external crates; no external oracle; no CI; no CLI-only product.

## Risks and fallbacks

- Dynamic dependencies can thrash: detect and report unstable graphs.
- Persistence corruption: checksums and atomic replace.
- UI graph layout: deterministic layered layout; no external layout library.
