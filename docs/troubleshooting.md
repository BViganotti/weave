# Troubleshooting

## The terminal prints a URL but no browser opens

Automatic launch uses the platform opener (`open`, `xdg-open`, `cmd /C start`).
Headless environments may not have one. Open the printed URL manually. It
contains the session token; do not share it while the process is running.

## 401 Unauthorized

The token is missing, expired (process restarted) or not in the cookie. Reload
the exact launch URL. Programmatic clients can send
`Authorization: Bearer <token>`. The token is printed once at startup and is not
recoverable from the server.

## 403 Forbidden

The Host or Origin did not match the loopback Studio origin. Use
`http://127.0.0.1:<port>` (or `localhost:<port>`), do not set a foreign Host, and
do not POST from another origin. DNS-rebinding and cross-site requests are
deliberately rejected.

## The port is in use

Set `WEAVE_PORT` to another port or unset it for an ephemeral port. The server
binds only `127.0.0.1`.

## Cache files are not appearing

Set `WEAVE_MEMORY_CACHE=0` (or unset) and `WEAVE_CACHE_DIR` to a writable
directory. The default platform directory is printed in the notice if creation
fails; the Studio falls back to memory and keeps working.

If the cache is disabled in the API, the ledger shows `disabled` and the cache
endpoints return `{"ok":false}`.

## “cache entry not found”

Another request removed it, or the ledger is stale. Refresh state. Keys are
content hashes, not node ids; removing a key affects every graph that shares that
pure computation.

## A commit says “unsupported” when removing a node

Something still declares or observes the node. Remove dependents first, then the
node. This avoids dangling inputs.

## A cycle is rejected even though a `select` would not read it

Declared graphs must be acyclic. Latent cycles are rejected because a later
condition change could activate them. Restructure the graph or split the
computation.

## A node is “affected” but its value did not change

The affected set is the observed closure, not the subset of changed values. The
node was visited, evaluated to the same value and appears under `unchanged`.
This is documented minimality behavior.

## Cache warm rebuild is not faster

At small graph sizes, hashing and decoding can cost more than recomputation.
The cache is most useful across sessions or when computations are expensive.
`bench/RESULTS.md` reports the measured cache path honestly.

## Fuzzer exits with code 1

It found a caught panic or invariant failure. The output names the target, seed
and a hex preview. Reproduce with the same `--seed` and target. If the failure is
in the harness rather than Weave, reduce the seed’s iteration count to isolate
the case.

## Playwright says it cannot find the module

Use `tests/browser/run.sh`; it locates an already installed Playwright package
whose version matches the CLI and sets `NODE_PATH`. It never downloads. If none
is installed, install Playwright for development or skip the browser gate; the
Rust HTTP tests still cover the server.

## `cargo test --release` is slow

The random-DAG acceptance suite builds 1,000 graphs and a full reference rebuild
per graph. This is intentional correctness work. For a faster loop use
`cargo test -p weave-core` while editing a lower layer.

## Where are the logs?

There is deliberately no log file and no terminal interaction after launch. The
Studio shows typed error toasts and a timeline. Fuzz and benchmark output goes to
stdout/stderr. Remove `target/` and `test-results/` freely; they are generated.
