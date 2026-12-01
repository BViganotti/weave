# Milestone map

`PLAN.md` defines six milestones. Development proceeded in vertical slices under
those headings; commit subjects use area prefixes rather than milestone numbers.
This page maps the delivered work back to the plan.

## P0 — Scaffold

Cargo workspace, dependency-free crates, README, MIT license, Makefile,
rustfmt/clippy settings, changelog and architecture docs. No CI and no external
crates.

## P1 — Graph and values

Typed values with bounded validation; canonical codec; node labels and stable
ids; declared inputs; observed deps; graph construction; cycle rejection;
topological order; dependency-closure propagation; aggregate value accounting.
Tests cover every value type, codec truncation/corruption and graph invariants.

## P2 — Transactions and propagation

Atomic operations with id/label resolution; staging/rollback; dirty roots;
closure planning; deterministic Kahn ordering; pure executor with read plans;
short-circuit dynamic dependencies; deterministic trace hashes; engine reports
and bounded history. Acceptance tests compare commits to closure counts and full
rebuilds.

## P3 — Cache

In-tree SHA-256; content keys over recipe and read values; canonical payloads;
self-validating persistent entry format; atomic temp+rename writes; stale temp
cleanup; checksum and key verification; corrupt-entry rejection; integrity scan;
LRU eviction by count and bytes; restart and corruption tests; single-entry and
clear operations.

## P4 — Queries and observers

Live queries (`sum`, `count`, `min`, `max`, `collect`, `any`, `all`) gated by
changed inputs; error clearing; query limits; bounded observer queues with
filtering, drop counters and unsubscribe. Studio drives them; tests cover
change-gating and unrelated edits.

## P5 — Studio

Loopback HTTP/1.1 server; token/cookie/Host/Origin security; embedded original
assets; JSON parser/serializer; state/commit/reset/query/cache/export/SSE
endpoints; two scenarios; dashboard, deterministic layered graph with observed
and latent edges and filtering, inspector, cache ledger, queries and timeline.
Playwright drives the demo end to end.

## P6 — Hardening

1,000 random DAGs against full rebuild and minimality; 1,000 malformed graph edits
and mutated JSON inputs under panic isolation; fuzz targets for JSON, codec and
graph; deterministic trace replay; cache integrity; hard-limit tests; golden
recipes; public API integration tests; browser scenario; benchmark harness;
limitations, security, coverage, verification and final report.

## Deviations and notes

* The plan’s suggested commit ranges were not used as quotas. Work was committed
  by vertical slice and the repository has more than the required minimum.
* The UI additions (export, filter, cache removal, state download) are within
  scope: they expose existing engine/cache/cache-ledger behavior, not new product
  categories.
* The fuzzer is custom rather than cargo-fuzz to preserve the no-external-crates
  rule and deterministic reproduction.
* Benchmarks are custom for the same reason.
* No CI/CD exists by requirement; the release checklist and Makefile replace it.
