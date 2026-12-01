# Evaluation semantics

This document is the precise contract of the engine. It describes what Weave
guarantees, what it deliberately does not guarantee, and how the counters in a
commit report are defined.

## Values

A value is one of `int(i64)`, `float(f64)`, `bool`, `string` (UTF-8),
`blob` (bytes) or `list`. Floats must be finite. Float equality is bitwise, so
`0.0` and `-0.0` are distinct values and NaN never occurs. Lists are ordered and
may contain any valid value, including other lists, up to the nesting limit.

Values are validated at every trust boundary: graph assignment, transaction
input, codec decode, cache read and API parse. Limits are listed in
[limits.md](limits.md).

## Nodes

A node has:

* a unique label;
* a stable id that is never reused;
* a pure recipe;
* an ordered list of **declared inputs**;
* the subset of inputs it **observed** on its last successful evaluation;
* an optional value, a value revision and a state (`empty`, `dirty`, `clean`).

Declared inputs are what a recipe *may* read. Observed dependencies are what it
*did* read. `select`, `and` and `or` short-circuit, so their observed edge set
can be smaller than their declared set. The Studio draws unobserved declared
edges as dashed “latent” edges.

The declared graph must be acyclic. Self-inputs, duplicate inputs and cycles are
rejected before a transaction commits. Observed dependencies are always a
subset of declared inputs.

## Transactions

A transaction is an ordered list of at most 256 operations: add, set value, set
inputs, set recipe, rename, remove. Operations resolve node references by id or
by label; a label may refer to a node added earlier in the same transaction.

Commit proceeds as follows:

1. Clone the current graph into a staging copy.
2. Apply every operation. Any structural error aborts the whole transaction.
3. Compute dirty roots: added nodes, explicitly changed values and structural
   changes. Renames and removals do not dirty values.
4. Propagate the roots over **observed** edges to obtain the affected closure.
5. Evaluate the affected computed nodes in declared topological order.
6. Update observed edges to the reads performed in this evaluation.
7. Verify graph invariants and compute a deterministic trace hash.
8. Swap the staging graph in.

Any validation or evaluation failure restores the previous graph exactly. The
generation does not advance and the failure counter increments. Cache entries
written by the failed attempt remain: they are pure content-addressed results
and remain valid for their key.

Removing a node that any other node still declares or observes is rejected.
This avoids dangling edges; delete dependents first.

## Minimal recomputation

The **dirty closure** is the set of nodes that may observe a changed root,
transitively, using the observed edges present before the transaction. The
report’s `dirty` list is exactly this closure.

Every computed node in the closure is visited. With the cache disabled:

```
recomputed == dirty minus const inputs
```

With the cache active, a visited node may instead be served by the content cache
and appears in `cache_hits`. In both cases:

```
recomputed + cache_hits == dirty minus const inputs
```

Const inputs are not recomputed; they are values supplied by the transaction.
Nodes outside the closure are never visited. Nodes whose recomputed value is
equal to their previous value are listed in `unchanged`; their revision does not
move and downstream nodes are not additionally dirtied.

### Dynamic edges are conservative in one direction

Observed edges can change during evaluation. The closure is computed from the
edges known before the transaction, which is the only sound choice: Weave cannot
know a future branch without evaluating the condition. If a condition flips, the
node is in the closure through the condition edge. Nodes that were previously
read but are no longer read may have been visited once more than strictly
necessary. They are never skipped when needed. The next transaction uses the new
edges.

## Ordering

Evaluation order is the graph’s full topological order over declared inputs,
filtered to the dirty closure. Kahn’s algorithm breaks ties by node id. Declared
inputs are used, not only observed ones: a node may read a latent input after a
condition flips, and that input must already be current.

The report’s `order` list is exactly the evaluated order and is deterministic.

## Revision and equality

A node’s revision increases by one if and only if its typed value changed.
Re-evaluating to the same value is not a change. Integer/float equality is
type-strict, so `Int(1)` and `Float(1.0)` are different values.

## Determinism

Given the same starting graph, the same transaction sequence and the same
engine configuration, values, dirty sets, evaluation order and trace hashes are
identical. Trace hashes are independent of cache hits, wall-clock time and
memory addresses. A trace includes the transaction intent, dirty plan, resulting
values and observed edges.

Map iteration is ordered and every tie is broken deterministically. Timing data
in reports is for humans and is excluded from the trace.

## Errors

Errors carry a stable category, a bounded message, an optional node id and an
optional path. Categories are `limit`, `invalid_value`, `not_found`,
`duplicate`, `cycle`, `eval`, `transaction`, `unsupported`, `corrupt` and `io`.
Malformed input returns an error; it never panics.

Evaluation errors are atomic. The Studio shows the error and keeps the last
committed graph. There are no partially failed nodes in the graph.
