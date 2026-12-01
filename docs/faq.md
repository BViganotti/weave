# FAQ

## Is Weave a database?

No. It has no durable graph, no queries over history, no schema migrations and no
concurrent transactions. The only persistence is a disposable content cache.

## Is it a build system?

No. Recipes are pure data operations. There is no process execution, file
watching, dependency on shell commands or artifact store. A host could use the
engine to schedule its own work, but that host is not this project.

## Why are user-defined functions not supported?

A closure cannot be hashed, sent to another process or safely cached without a
stable identity and purity contract. Recipes are an enum so that keys, traces and
persistence are sound. Extending the enum is a deliberate source change.

## Why does a node show as affected when its value did not change?

The affected set is the observed dependency closure. Every computed node in that
closure is visited. If it evaluates to the same value, it appears in `unchanged`
and its revision does not move. This makes minimality auditable: closure size is
known before evaluation. It is not the same as “only values that changed were
recomputed.”

## Why did an unread branch not invalidate my select?

`select`, `and` and `or` only read the branch they need. Observed dependencies
are what invalidate. A latent branch is drawn dashed in the graph. When the
condition flips, the select is dirty through the condition and adopts the new
branch.

## Can a select cache hit be wrong if the unread branch changed?

No. The cache key includes the condition and the selected branch values, not the
latent branch. The cached result is a function of exactly the read set. If the
condition flips, the key changes; if the selected value changes, the key changes.

## Is the cache an oracle?

No. It is only a performance optimization. Every entry is checksummed and
validated. A miss, corruption or cleared directory leads to recomputation, never
to a fabricated value.

## Why does a cache entry have no node label?

Keys are intentionally graph-independent: recipe plus read values. The same
computation shares an entry across graphs, so there is no single node to label.
The Studio shows the content key and size.

## Why is a cycle rejected if it would never execute?

Declared inputs define a static graph that must be acyclic. Allowing latent cycles
would make future branch changes unsafe and complicate topological guarantees.
Restructure the graph instead.

## Why can’t I remove a node?

Something still declares or observes it. Remove dependents first. This prevents
dangling inputs and dangling observed edges.

## What happens when evaluation fails?

The whole transaction rolls back. The generation does not advance. The previous
graph remains byte-for-byte usable, and the error carries a kind, node and
message. Cache entries written before the failure remain valid pure results.

## Is evaluation parallel?

No. One engine is single-threaded and the Studio serializes requests behind a
mutex. Determinism and rollback simplicity are prioritized.

## Does the browser open automatically?

Yes by default. Set `WEAVE_NO_OPEN=1` for headless use. The URL and token are
printed; the server only binds `127.0.0.1`.

## Can I use it from another machine?

No. Loopback only. There is no TLS, multi-user auth or remote mode.

## Are numbers in BENCHMARKS.md reproducible?

They are honest local measurements, not guarantees. Run the same command on the
same machine/profile. Trace hashes exclude timing, so determinism does not depend
on benchmark noise.

## How do I report a failure?

Use the seed printed by the fuzzer, or the seed printed by the random DAG test
failure. The generators are fully deterministic. Include the command, commit and
platform. There is no external oracle; a minimal reproducer is the most useful
artifact.
