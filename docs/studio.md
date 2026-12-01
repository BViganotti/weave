# Studio guide

The Studio is a local browser workbench served by the same Rust process as the
engine. There is no terminal interaction after launch and no external network
access.

```sh
cargo run --release -p weave-studio
```

The launcher binds `127.0.0.1` on an ephemeral port, prints a tokenized URL and
opens the default browser. The URL contains a 256-bit random token. All API and
SSE requests require that token, the cookie issued by the root document, or an
`Authorization: Bearer` header. The server checks Host and Origin as well; see
[security.md](security.md).

## Launcher configuration

| Variable | Meaning |
|---|---|
| `WEAVE_PORT` | fixed port; default is an ephemeral port |
| `WEAVE_NO_OPEN` | `1` suppresses automatic browser launch |
| `WEAVE_MEMORY_CACHE` | `1` disables persistent cache files |
| `WEAVE_CACHE_DIR` | cache directory override |
| `WEAVE_TOKEN` | fixed token for scripted browser tests |

## Views

### Dashboard

A scenario-aware sheet. Input cells are editable; computed cells show values,
revisions, recipes and hints. The activity panel shows the last transaction:
affected closure, recomputed nodes, cache hits, value changes, timing and trace.
Editing a cell is a real transaction, not a visual toy.

### Graph

A deterministic layered SVG layout. Layers are longest-path depth; ordering uses
barycenter sweeps and stable label/id tie-breaks. Solid edges were observed;
dashed edges are declared but latent. The last affected closure is tinted. Click
a node for its recipe, value, revision, declared inputs and observed deps.
Controls: wheel zoom, drag pan, +/−, Fit, latent-edge and value toggles.

### Cache

Live ledger of the content-addressed store with SHA hits/misses/puts, corruption
count, evictions and per-entry keys/sizes/LRU clocks. Verify integrity reads and
checks every entry; Clear removes entries (not source data).

### Queries

Live aggregations (`sum`, `count`, `min`, `max`, `collect`, `any`, `all`) over
declared node inputs. A query recomputes only when one of its inputs changes.
Errors clear the value instead of serving stale results. New queries are added
from the form; each can be removed.

### Timeline

Bounded history of commits and audits with operation counts, affected/recomputed
counts, cache hits, wall-clock time and deterministic trace hashes.

## Keyboard

| Key | Action |
|---|---|
| `1`..`5` | switch views |
| `?` | help dialog |
| `Enter` in a cell | commit the edit |
| `Escape` in a cell | revert the edit |
| `Escape` in help | close |

## Scenarios

* **Margin spreadsheet** — rows → totals → tax/average; a threshold drives
  `select` nodes whose unread branches are latent.
* **Service pulse** — rates, thresholds, booleans and a status label; the status
  branch is dynamic.

Switch scenarios from the header. The cache is preserved across a reset; query
sets and observer queues are rebuilt.

## HTTP API

All endpoints require authentication and a loopback Host. POST bodies are JSON.
Errors use `{"error":{"kind","message","node","path"}}`.

| Method | Path | Purpose |
|---|---|---|
| GET | `/api/health` | status summary |
| GET | `/api/state` | complete graph, values, stats, queries, cache, report |
| GET | `/api/scenarios` | scenario metadata |
| GET | `/api/events` | SSE change stream |
| POST | `/api/commit` | `{"ops":[ ... ]}` transaction |
| POST | `/api/rebuild` | audit rebuild; report |
| POST | `/api/reset` | `{"scenario":"spreadsheet"|"metrics"}` |
| POST | `/api/query` | `{"name","kind","inputs":[refs]}` |
| POST | `/api/query/remove` | `{"id":n}` |
| POST | `/api/cache/verify` | integrity scan |
| POST | `/api/cache/clear` | remove entries |

Node references are decimal ids or labels. Transaction ops:

```json
{"op":"set_value","node":"A1","value":20}
{"op":"add","label":"Extra","recipe":"add","inputs":["A1","A2"]}
{"op":"set_inputs","node":"Extra","inputs":["A2"]}
{"op":"set_recipe","node":"Extra","recipe":"sum"}
{"op":"rename","node":"Extra","label":"Renamed"}
{"op":"remove","node":"Renamed"}
```

Values are JSON scalars/arrays, plus `{"$blob":"hex"}` for bytes. JSON `null` is
not a Weave value. Requests are bounded at 1 MiB body, 16 KiB headers, 8 KiB
request line, 48 levels of JSON nesting and 100,000 JSON nodes.

SSE sends `event: change` with a JSON payload containing sequence, node, label,
old/new value and revision. The stream emits heartbeats and reconnects
automatically. A scenario reset replaces observers; the browser reconnects.

## Demo flow

1. Edit `A1` from 12 to 20. Row 1, totals, tax, average and the status path
   recompute; Row 2/3 and Total B do not.
2. Open Graph and see the amber closure; dashed branches are latent.
3. Set High threshold above the total; `select` flips and the observed edge set
   changes.
4. Return A1 to 12 and look for a cache-hit badge in the sheet and ledger.
5. Add a query over selected cells; edit an input and watch its recomputation
   count move only when an input changed.

## Playwright

`tests/browser/studio.spec.js` drives this entire flow against a real server.
Use `tests/browser/run.sh` (no network; it reuses an installed Playwright).
The server is started by `playwright.config.js` with a fixed test token and
memory cache.
