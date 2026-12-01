# Contributing

Weave is a standard-library-only Rust workspace. Before changing code, read
`docs/semantics.md` and `docs/design.md`; the engine's guarantees are the
product.

## Ground rules

* Stable Rust, no external crates, no vendored code, no network at runtime.
* No `unsafe` (workspace lint is `forbid`).
* No CI workflows. Verification is local via `make check` and `make verify`.
* Keep every commit buildable and tested.
* Bounds before allocations: every parser and container change needs a limit
  and a malformed-input test.
* Never fake minimality, cache hits, benchmarks or coverage. A limitation goes
  in LIMITATIONS.md; an unsupported idea goes in the issue, not in a mock.
* The UI is original HTML/CSS/JS compiled into the binary. No CDN, external
  fonts or third-party scripts.

## Workflow

```sh
cargo fmt --all
cargo test
cargo test --release
RUSTFLAGS="-D warnings" cargo build --release
make browser      # if Playwright is installed locally
make fuzz
make bench
make coverage
```

For UI changes, run the Studio and verify in a real browser. For engine changes,
add a unit test and extend the acceptance suite when the change affects closure,
ordering, rollback, cache keys or trace determinism.

## Commit shape

Small vertical slices. A commit should include code, tests and docs when it
changes behavior. Commit messages use a lowercase area prefix, for example:

```
core: reject duplicate observed dependencies
cache: quarantine checksum failures
studio: expose single-entry cache removal over HTTP
docs: explain benchmark methodology
```

Do not add generated `target/`, `test-results/` or `node_modules/`.

## Cache and trace changes

Any change to value encoding, key derivation or entry layout must bump
`CACHE_FORMAT_VERSION` and update `docs/cache-format.md`. Any change to trace
inputs must keep traces independent of cache hits, timing and memory addresses;
add a replay test.

## Reporting a bug

Include the command, commit, platform and, for random DAG/fuzz failures, the
seed printed by the tool. Minimal reproducers are more valuable than long logs.
