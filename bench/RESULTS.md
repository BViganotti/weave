# Benchmark results

Generated locally by `cargo run --release -p weave-bench -- --write`.
These are real measurements from the run recorded below, not targets or estimates.
Wall-clock numbers are for humans; deterministic trace hashes never include timing.

```
os=macos arch=aarch64 profile=release epoch_seconds=1796134179 engine=0.1.0
```

| scenario | nodes | runs | mean µs | min µs | max µs | served |
|---|---:|---:|---:|---:|---:|---:|
| chain edit (root) | 65 | 101 | 340.1 | 47.0 | 3237.0 | 64 |
| chain edit (root) | 513 | 101 | 2113.3 | 500.3 | 7602.8 | 512 |
| chain edit (root) | 2049 | 31 | 7613.9 | 1954.7 | 8380.5 | 2048 |
| star edit (fan-out) | 513 | 51 | 1236.9 | 498.3 | 1401.2 | 256 |
| dynamic selects | 257 | 51 | 988.6 | 293.0 | 1060.3 | 255 |
| full rebuild | 513 | 21 | 1057.3 | 1041.0 | 1078.3 | 512 |
| cache-warm rebuild | 513 | 51 | 1193.6 | 1156.9 | 1392.6 | 256 |

Reproduce on your machine with the same command. Compare only runs on the same
machine and profile. The benchmark crate is not part of the product binary.
