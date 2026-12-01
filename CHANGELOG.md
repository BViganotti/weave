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

### Notes
- Weave is developed in vertical slices. Every commit is expected to build and
  pass the test suite. The full history is part of the deliverable.

<!-- New entries are added at the top of Unreleased as work lands. -->
