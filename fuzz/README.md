# Fuzzing

Weave ships a deterministic, dependency-free fuzzer. It uses its own PRNG and
`catch_unwind`; cargo-fuzz/libFuzzer is not required and no network access is
used.

```sh
cargo run --release -p weave-fuzz
cargo run --release -p weave-fuzz -- --iterations 200000 --seed 7
cargo run --release -p weave-fuzz -- --target json
cargo run --release -p weave-fuzz -- --target codec
cargo run --release -p weave-fuzz -- --target graph
```

Targets:

* **json** — mutates a small original corpus and random bytes, then runs the
  strict JSON parser, serializer round-trip, value parser and transaction
  request parser.
* **codec** — feeds random bytes to the canonical value decoder, checks that
  accepted bytes are canonical, and round-trips randomly authored values.
* **graph** — applies malformed and valid random transactions to a live engine,
  asserting that failed commits never advance the generation or break graph
  invariants.

Every failure prints the exact seed and a hex preview. Reproduce with
`--seed <value> --iterations 1` if the case ordering matters, or run the target
with the same seed and iterate. The default is 20,000 cases per target.

The fuzzer is a development tool; the product has no network or fuzz runtime
dependency. No corpus is required for the targets to work.
