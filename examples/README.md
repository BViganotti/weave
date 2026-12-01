# Weave examples

Runnable, headless examples of the same library the Studio drives. They print
real reports and values; there are no mocked results.

```sh
cargo run -p weave-examples --example spreadsheet
cargo run -p weave-examples --example dataflow
cargo run -p weave-examples --example cache
cargo run -p weave-examples --example observers
cargo run -p weave-examples --example rollback
```

| Example | Shows |
|---|---|
| `spreadsheet` | editing one cell recomputes only its dependent closure |
| `dataflow` | dynamic select edges; an unread branch does not invalidate |
| `cache` | persistent content-addressed cache shared across engine sessions |
| `observers` | live queries, change-gated recompute and observer queues |
| `rollback` | atomic evaluation failure and cycle rejection |

The examples use the public crates directly. `weave-studio` is a client of the
same API, not a separate implementation.
