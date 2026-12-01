# Hard limits

These values live in `weave-core/src/limits.rs` and are enforced by every layer.
They are deliberately small enough that a malformed request cannot exhaust the
process and large enough for interactive developer data.

## Graph and values

| Limit | Value |
|---|---:|
| nodes per graph | 4,096 |
| label bytes | 128 |
| declared inputs per node | 128 |
| transaction operations | 256 |
| value nesting | 32 |
| list items | 4,096 |
| string bytes | 1 MiB |
| blob bytes | 1 MiB |
| canonical encoded value | 4 MiB |
| total value bytes per graph | 64 MiB |

## Cache

| Limit | Value |
|---|---:|
| payload | 4 MiB |
| default entries | 512 |
| default cache bytes | 64 MiB |
| configurable entries | 100,000 |
| configurable bytes | 8 GiB |
| entry file overhead | 73 bytes |
| directory scan | 200,000 files |

## HTTP and JSON

| Limit | Value |
|---|---:|
| concurrent connections | 64 |
| request line | 8 KiB |
| headers | 16 KiB / 128 fields |
| header line | 4 KiB |
| body | 1 MiB |
| path | 2 KiB |
| query string | 8 KiB / 64 pairs |
| JSON nesting | 48 |
| JSON nodes | 100,000 |
| SSE watchers | 128 |
| SSE queue per watcher | 256 |
| SSE stream duration | 1 hour |
| connection read timeout | 5 s |
| connection write timeout | 10 s |

## Reports and queries

| Limit | Value |
|---|---:|
| report history | 64 summaries |
| last report | one full report, bounded by graph/value budgets |
| live queries | 64 |
| query name | 64 bytes |
| observer events queued | 256 per watcher |

## Failure behavior

Exceeding a limit returns `ErrorKind::Limit` with a message naming the bound.
The transaction does not apply, the generation does not advance and no value is
partially written. HTTP maps limits to 413 where appropriate. Cache values that
cannot fit are rejected and counted; they never become hits.

Changing a limit can affect cache keys only if the cache format version or key
derivation changes. Current keys cover recipe and read values, so a limit that
rejects a value before caching simply prevents that entry.
