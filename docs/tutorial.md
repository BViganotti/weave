# Tutorial

This walkthrough goes from a clean checkout to a visible incremental edit in
about five minutes. It uses only local commands.

## 1. Verify the toolchain and tests

```sh
cargo --version     # stable Rust
cargo test
```

No crates are downloaded. The lockfile contains only workspace members.

## 2. Run the headless example

```sh
cargo run -p weave-examples --example spreadsheet
```

Expected shape (values are real engine output):

```
initial commit: 12 nodes, 12 values changed, trace ...
  A1       const 12
  ...
edit A1 -> 20
  affected   ["A1", "Row1", "Total", "Tax"]
  recomputed ["Row1", "Total", "Tax"]
  Row2 untouched: true
```

The key observation is that `Row2` and `B2` are not in the affected list.

## 3. Start the workbench

```sh
cargo run --release -p weave-studio
```

The terminal prints one URL and the default browser opens. The URL contains a
one-time token. The server is loopback-only. If the browser does not open, paste
the URL manually.

## 4. Edit a cell

On **Dashboard**, change `A1` from `12` to `20` and press Enter.

* Cells in the affected closure get an amber edge and flash.
* The activity panel lists the exact value changes and recomputed nodes.
* The trace hash at top right changes.
* Row 2 and Row 3 stay at 13 and 14.

This is a transaction: if the edit is invalid, the old graph remains and an
error toast appears.

## 5. Inspect the graph

Open **Graph**.

* Solid edges were observed. Dashed edges are latent declared inputs.
* The last affected closure is tinted amber.
* `Status` and `Pick` are dynamic selects. One branch is dashed; flipping
  `High threshold` flips the observed edge on the next evaluation.
* Click a node to see its recipe, value, revision, inputs and observed deps.

Zoom with the wheel, drag to pan, and use **Fit** for the whole graph.

## 6. Revisit a value and inspect the cache

Return `A1` to `12`. The value path recomputes, and some unchanged nodes (for
example `Status`) may be served from the content cache. The sheet shows a small
`cache` badge; the **Cache** tab shows the ledger keyed by content, plus hit
counters. **Verify integrity** reads every entry and checks its checksum.

The cache is disposable. Clear it and the next evaluation recomputes the same
values.

## 7. Add a query

Open **Queries**. Add a name, choose `sum`, select two input checkboxes and add.
Edit one of those inputs. The query’s recomputation counter moves. Edit an
unrelated node; it does not. Queries never poll the graph.

## 8. Audit

Press **Audit rebuild**. Every node is marked dirty and evaluated in order. In a
correct state the audit reports `0 value changes`; computed nodes may be served
from the cache. This is also the full-rebuild reference used by tests.

## 9. Test the boundaries

```sh
cargo run --release -p weave-fuzz -- --iterations 20000
cargo run --release -p weave-bench
tests/browser/run.sh
```

The fuzzer reports seeds for any failure. The benchmark writes real local
numbers only with `--write`. The browser script drives the same workbench with
Playwright.

## Where to read next

* [semantics.md](semantics.md) for the exact recompute contract.
* [recipes.md](recipes.md) for every operation.
* [cache-format.md](cache-format.md) for entry bytes and integrity.
* [studio.md](studio.md) for API and UI details.
* [LIMITATIONS.md](../LIMITATIONS.md) for deliberate boundaries.
