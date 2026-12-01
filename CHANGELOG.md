# Changelog

All notable changes to Weave are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/) and semantic versioning.

## [Unreleased]

_Nothing yet._

## [0.1.0] - 2026-12-01

### Added
- Cargo workspace and the `weave-core` crate.
- Typed values: int, float, bool, string, blob and list, with bounded
  validation and deterministic (bitwise) float equality.
- Graph nodes with pure recipes, declared inputs and observed dependencies.
- Bounded graph construction, label index, cycle rejection, topological
  ordering and dependency-closure propagation.
- Project documentation, MIT license, Makefile and changelog.

- Atomic transactions with id/label resolution, exact rollback, cycle rejection
  and deterministic topological recomputation.
- Dynamic observed dependencies for `select`, `and` and `or`, plus latent edge
  display.
- Content-addressed cache: in-tree SHA-256, canonical value encoding,
  checksummed persistent entries, atomic writes, integrity scan and LRU
  eviction.
- Deterministic trace hashes independent of cache hits and wall-clock time.
- Incremental live queries (`sum`, `count`, `min`, `max`, `collect`, `any`, `all`)
  and bounded observer queues.
- Engine reports with affected closure, recompute set, cache hits, changes,
  unchanged nodes, generation and history.
- Bounded graph-wide value accounting and per-request limits.
- Local Studio on loopback with random token, strict Host/Origin checks, HttpOnly
  SameSite cookie, CSP, embedded original HTML/CSS/JS, SSE change stream and
  auto-open launcher.
- Workbench views: dashboard/sheet, deterministic layered graph with latent and
  observed edges, node inspector, cache ledger with verify/clear/remove, live
  query cards and timeline with traces.
- Two scenarios (margin spreadsheet and service pulse) and a headless example
  crate (`spreadsheet`, `dataflow`, `cache`, `observers`, `rollback`).
- Acceptance suite: 1,000 random DAGs against full rebuild and closure
  minimality, 1,000 malformed graphs and mutated JSON, cache restart/corruption
  and eviction, golden recipes, limits and public API tests.
- Playwright browser scenario with a no-network runner.
- Deterministic fuzz targets for JSON, codec and graph transactions with seed
  reporting.
- Benchmark crate with chain, fan-out, dynamic, full rebuild and cache-warm
  scenarios and a generated results file.
- Documentation for semantics, recipes, cache format, Studio, security, limits,
  testing, performance, design, troubleshooting and release verification.

### Notes
- Weave is developed in vertical slices. Every commit is expected to build and
  pass the test suite. The full history is part of the deliverable.

<!-- New entries are added at the top of Unreleased as work lands. -->
