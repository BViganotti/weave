# Glossary

**Node** — a labelled, typed computation or input. Has declared inputs, an
observed dependency set and a current value.

**Declared input** — a node a recipe is allowed to read, in argument order. All
declared edges form the static graph, validated acyclic.

**Observed dependency (dep)** — a declared input actually read during the last
successful evaluation. Only observed edges invalidate.

**Latent input** — a declared input that the last evaluation did not read, e.g.
the unselected branch of a `select`. Shown dashed in the Studio.

**Recipe** — a pure data operation (`add`, `sum`, `select`, …). Cannot perform
I/O or capture mutable state.

**Const node** — an input whose value is assigned by transactions. Not computed.

**Transaction** — an ordered, bounded list of graph edits applied atomically.

**Commit** — the engine operation that stages a transaction, propagates
invalidation, evaluates, verifies and swaps the graph. On error it rolls back.

**Generation** — monotonic event number, incremented by each successful commit or
audit rebuild.

**Revision** — per-node counter that increments only when the typed value
changes.

**Dirty root** — a node explicitly changed by a transaction, or a newly added
node. Propagation starts here.

**Affected closure** — transitive observed dependents of the dirty roots,
including the roots. This is the `dirty` list.

**Recompute set** — computed nodes visited and evaluated (cache misses). With no
cache, equals the closure minus const inputs.

**Unchanged node** — a computed node that was evaluated but produced an equal
value; its revision does not move.

**Cache hit** — a computed node whose content key found a verified, decoded value.
It is not recomputed.

**Content key** — SHA-256 over the cache format version, recipe name and canonical
bytes of the values the recipe reads. Independent of labels, node ids and time.

**Trace hash** — deterministic hash of the transaction intent, closure, order and
resulting values/edges. Excludes timings and cache-hit classification.

**Audit rebuild** — marks all nodes dirty and evaluates them in order. Used as a
full-rebuild reference and as the Studio’s consistency button.

**Observer** — a bounded queue of change events for all nodes or a filtered set.

**Live query** — an aggregation over declared node inputs that recomputes only
when an input changes.

**Studio** — the local loopback browser workbench, not a CLI.

**Scenario** — a built-in demo graph plus layout hints and initial queries.

**SSE** — Server-Sent Events used to stream committed changes to the browser.

**Session** — `weave_studio::Studio`: engine + queries + observers + scenario.
