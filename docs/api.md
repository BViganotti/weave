# Library and HTTP API

The engine is a library. The Studio and examples use the same public API; there
is no hidden test path.

## Build a graph and commit

```rust
use weave_core::{NodeRef, Recipe, Transaction, TxOp, Value};
use weave_sched::Engine;

let mut engine = Engine::new();
let tx = Transaction::from_ops(vec![
    TxOp::add("A1", Recipe::Const, vec![]),
    TxOp::set_value("A1", Value::Int(12)),
    TxOp::add("B1", Recipe::Const, vec![]),
    TxOp::set_value("B1", Value::Int(4)),
    TxOp::add("Row", Recipe::Add, vec![NodeRef::label("A1"), NodeRef::label("B1")]),
])?;
let report = engine.commit(&tx)?;
assert_eq!(engine.graph().get_by_label("Row").unwrap().value(), Some(&Value::Int(16)));
assert_eq!(report.recomputed.len(), 1);
```

`commit` is atomic. On error the graph, generation and last report are restored.
The error carries a stable kind, a node id when relevant and a dependency path
for cycles.

## Edit one value

```rust
let tx = Transaction::from_ops(vec![TxOp::set_value("A1", Value::Int(20))])?;
let report = engine.commit(&tx)?;
println!("dirty: {:?}", report.dirty);
println!("recomputed: {:?}", report.recomputed);
println!("cache hits: {:?}", report.cache_hits);
println!("trace: {}", report.trace);
```

The report also includes `changes` with old/new values and revisions,
`unchanged`, `order`, added/removed/renamed ids, operation count and elapsed
time. Timing is excluded from `trace`.

## Cache

```rust
use weave_cache::CacheConfig;

let mut engine = Engine::from_graph_with_cache(graph, CacheConfig::memory())?;
engine.rebuild()?;                          // populate
let report = engine.rebuild()?;             // warm
assert_eq!(report.recomputed.len(), 0);
println!("{:?}", engine.cache_stats());
for entry in engine.cache_entries().unwrap_or_default() { /* ledger */ }
let verify = engine.verify_cache();          // Option<VerifyReport>
```

Persistent:

```rust
let config = CacheConfig::persistent("/path/to/cache").with_limits(512, 64 << 20);
let engine = Engine::from_graph_with_cache(graph, config)?;
```

Use `Engine::new()` or `Engine::from_graph()` for no cache. `rebuild` marks every
node dirty and evaluates it in order; it is the audit/full-reference path.

## Queries and observers

```rust
use weave_query::{ObserverHub, QueryKind, QuerySet};

let mut queries = QuerySet::new();
let query = queries.add("total", QueryKind::Sum, vec![a, b], engine.graph(), engine.generation())?;

let mut hub = ObserverHub::new();
let watcher = hub.subscribe(Some(vec![a, b]))?;

let report = engine.commit(&tx)?;
hub.notify(&report);
let events = hub.drain(watcher, 32)?;
let updates = queries.refresh(
    &report.changes.iter().map(|change| change.node).collect(),
    engine.graph(),
    report.seq,
);
```

Queries only recompute when an input intersects the changed set. Observer queues
are bounded; overflow drops the oldest event and is counted in `stats`.

## Graph access

`Graph` exposes deterministic iteration by id, label lookup, `inputs`, `deps`,
`propagate`, `topo_order`, `check_invariants`, `value_bytes` and edge counts.
`Transaction` supports add, set value, set inputs, set recipe, rename and remove,
with `NodeRef::Id` or `NodeRef::Label`. Labels resolve during application, so
one transaction can add a node and use it by label.

## HTTP

The Studio server is an adapter over `Studio` (`weave-studio::session`). For a
scripted client:

```sh
TOKEN=...  # from the launch URL
curl -s -H "Authorization: Bearer $TOKEN" http://127.0.0.1:PORT/api/state
curl -s -X POST -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/json" \
  --data '{"ops":[{"op":"set_value","node":"A1","value":20}]}' \
  http://127.0.0.1:PORT/api/commit
curl -N -H "Authorization: Bearer $TOKEN" http://127.0.0.1:PORT/api/events
```

The full endpoint and op reference is in [studio.md](studio.md). Errors are
`{"error":{"kind","message","node","path"}}`; status codes are 400 for
validation/eval, 404 for missing nodes, 409 for cycle/unsupported/duplicate, 413
for limits and 500 for I/O/corruption.

## Concurrency

`Engine`, `QuerySet` and `ObserverHub` are single-threaded values. The Studio
wraps them in one `Mutex`; HTTP requests serialize at that boundary. There is no
internal parallelism. Callers may build separate engines on separate threads;
there is no shared mutable global state. The cache directory assumes one writer.
