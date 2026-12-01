# Architecture

Weave is organized as a small stack of libraries plus one native launcher. All
I/O lives at the edges; the core is pure.

```
                       ┌─────────────────────────────┐
                       │         weave-studio        │
                       │  HTTP · SSE · embedded UI   │
                       └──────────────┬──────────────┘
                                      │
                       ┌──────────────┴──────────────┐
                       │         weave-query         │
                       │ live queries · observers    │
                       └──────────────┬──────────────┘
                                      │
                       ┌──────────────┴──────────────┐
                       │         weave-sched         │
                       │ plan · evaluate · reports   │
                       └───────┬──────────────┬──────┘
                               │              │
                   ┌───────────┴────┐  ┌──────┴──────────┐
                   │  weave-core    │  │  weave-cache    │
                   │ values · graph │  │ content store   │
                   └────────────────┘  └─────────────────┘
```

## Layers

### weave-core

Owns the data model and every structural invariant. It never evaluates recipes
and never touches the filesystem. `Graph` keeps a bidirectional view of the
graph:

* **declared inputs** — what a recipe may read;
* **observed dependencies** — what it read last time.

The declared graph must be acyclic and is validated before every mutation.
Observed edges are a subset of declared edges, are updated after evaluation,
and drive invalidation. Nodes have unique labels, monotonic ids and value
revisions that only increment on an actual value change.

Transactions are validated against a staging copy. The core exposes the
primitives; the scheduler owns the atomic commit including evaluation failure
rollback.

### weave-cache

Implements SHA-256, canonical value encoding checks and a content-addressed
store. A cache key covers the cache format version, the recipe name and the
canonical bytes of every value the recipe reads. It does not include labels,
node ids or wall-clock data, so entries are shareable across sessions and
graphs.

Persistent entries are self-validating: magic, version, key, length, payload and
checksum. A checksum failure is reported as corruption and the entry is
quarantined (removed). Writes go to a temporary file, are synced and atomically
renamed. LRU eviction is bounded by both entry count and total bytes.

### weave-sched

Plans and evaluates a commit:

1. clone the graph and apply the transaction (or fail atomically);
2. compute the observed dependency closure of the changed roots;
3. order the affected nodes by the declared topological order;
4. evaluate each node, using the content cache when possible;
5. update observed edges, revisions and states;
6. verify invariants and compute a deterministic trace hash;
7. swap in the new graph.

Evaluation is deterministic: map iteration is ordered, Kahn ordering breaks
ties by node id, and the trace hash excludes timing data. Errors roll the whole
transaction back, so an invalid edit can never leave half-updated values.

### weave-query

Live queries are small aggregations (`sum`, `count`, `max`, `collect`, …) whose
recomputation is gated by the set of changed nodes. Observers keep a bounded
queue of change events for one node or all nodes. Both are used by the Studio.

### weave-studio

Contains an original HTTP/1.1 server, JSON parser/serializer, SSE stream and the
compiled-in workbench assets. It binds only to `127.0.0.1`, generates a random
auth token, and opens the browser. The UI is plain HTML/CSS/JS; it has no CDN
or external font dependencies.

## Invariants

* Node ids are never reused; labels are unique.
* Declared graphs are acyclic; removal requires zero referrers.
* `observed deps ⊆ declared inputs`.
* A value revision increments iff the typed value changed.
* Every value and request is bounded by the limits in `weave-core/limits.rs`.
* No unsafe code anywhere (`unsafe_code = "forbid"`).
* No panics on malformed input.
