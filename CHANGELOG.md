# Changelog

All notable changes to Weave are documented here. The format follows
[Keep a Changelog](https://keepachangelog.com/) and semantic versioning.

## [Unreleased]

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

### Notes
- Weave is developed in vertical slices. Every commit is expected to build and
  pass the test suite. The full history is part of the deliverable.

<!-- New entries are added at the top of Unreleased as work lands. -->
