# Design decisions

Weave is deliberately small. This page records the tradeoffs behind the shape of
the system, including the ones that make it less general.

## Data recipes, not closures

`Recipe` is an enum. That makes a computation hashable, cacheable across
processes, impossible to hide I/O in, and safe to evaluate without an ABI or
lifetime protocol. The cost is that users cannot register arbitrary functions in
v1. New recipes are a deliberate data-model change with tests, cache naming and
trace coverage.

## Declared inputs plus observed deps

Declared inputs let the engine validate arity, cycles and topology before
running anything. Observed deps are the exact subset read by short-circuiting
recipes and drive invalidation. Keeping both is the core of dynamic dependency
handling. The invariant `observed ⊆ declared` is checked on every commit.

A declared cycle is rejected even if a `select` would never read it. This is
conservative: it prevents latent cycles from becoming active later. Users can
restructure with a `select` over constants or remove the offending branch.

## Eager closure invalidation

The engine computes the observed-dependency closure of the roots before
evaluating. This is simple to reason about and makes the minimality claim
checkable: with no cache, the recomputed set equals the closure minus inputs.

An alternative is pull-based lazy invalidation. It can avoid visiting nodes when
a recomputed value is unchanged, but it makes the affected set depend on
evaluation order and is harder to audit. Weave reports unchanged evaluations
explicitly instead. The conservative cost for dynamic branch flips is documented
in semantics.md.

## Clone-and-swap transactions

A commit clones the graph, applies operations, evaluates, checks invariants and
swaps. This gives exact rollback with little code. The cost is O(graph) copying
per commit and doubled peak value storage. For a local graph bounded at 64 MiB
this is a deliberate trade for soundness and simplicity. A future undo log could
reduce the constant without changing semantics.

## Content-addressed cache, not a value store

Keys cover only the recipe and the values the read plan needs. There is no node
identity, label, graph id or clock in a key. Entries are therefore shareable
between scenarios and sessions. The cache is disposable: deleting it changes
performance, never results. It is not a database and does not store graph
topology.

Values are canonical encoded before hashing; float bits are preserved. Corrupt
entries are checksummed, rejected, removed and recomputed. The engine never
treats a cache miss as an error.

## No external crates

The project implements SHA-256, JSON, HTTP/1.1, SSE, LRU and the UI with the
standard library. This removes supply-chain and version drift, and makes the
whole behavior reviewable. It also means the project must maintain its own
parser limits and HTTP edge cases, which are tested directly.

No `unsafe` is allowed. No runtime code downloads assets. The binary contains
the HTML/CSS/JS.

## Deterministic layered graph

The browser lays out the graph with longest-path layering and deterministic
barycenter sweeps. There is no external layout library. Tie-breaks use labels
and ids. Evaluation order is Kahn topological order by id. Trace hashes exclude
wall-clock time and cache hit classification, so cache state does not change
them.

## API and cookie authentication

The Studio is loopback-only and uses a per-process random token. The root URL
sets an HttpOnly Strict cookie so subresources and EventSource authenticate
without JavaScript reading the token. Host and Origin checks block DNS rebinding
and cross-site requests. The response policy disables framing and inline code.
See security.md for the threat model and its limits.

## Bounded by construction

Every parser and container has an explicit cap. This is not an afterthought: it
is why fuzz campaigns can make a “no panic, no exhaustion” claim. Reports keep a
full last report plus bounded summaries; observer queues drop the oldest event
and count it rather than growing.

## Why not a CLI?

The product is the workbench and library. A command language would duplicate the
Studio API and invite a second, less-tested surface. There is no CLI-only
product. Examples, fuzz, bench and tests are separate development targets.
