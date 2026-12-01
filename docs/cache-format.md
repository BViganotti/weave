# Cache format

Weave’s cache is content-addressed and disposable. Losing it only costs
recomputation. It is not a database, not a log and not a source of truth.

## Keys

A cache key is SHA-256 over:

```
domain "weave.cache.key.v1"
format version (1 byte)
recipe name length + bytes
read-value count
for each value the recipe reads:
    canonical encoded length + bytes
```

Labels, node ids, graph identity, sequence numbers and timestamps are excluded.
Two graphs with the same recipe and the same read values share an entry. Values
are the canonical encoding from `weave-core::codec`; the encoding is
deterministic and includes float bit patterns.

The key covers only the values the **read plan** needs. A `select` cache key
therefore includes the condition and the selected branch, not the latent branch.

## Persistent entry

Files are named `<lowercase hex key>.c` in the cache directory.

```
offset  size  field
0       4     magic "WVCE"
4       1     format version (1)
5       32    key
37      4     payload length u32 LE
41      N     canonical value payload
41+N    32    SHA-256 over bytes 0..41+N
```

On read, every one of these is checked before decoding: magic, version, exact
file length, embedded key equals the requested key, payload length limit,
trailing bytes, checksum and value encoding. A failure is reported as
corruption. The file and its metadata are removed; the engine recomputes. A
corrupt entry is never returned as a hit.

Maximum payload is 4 MiB; the whole file is bounded by the same limit plus the
73-byte overhead.

## Writes

Writes are atomic:

1. create a unique temporary file in the cache directory;
2. write the complete entry and `sync_all`;
3. rename over the target (with a remove-and-retry fallback for platforms that
   do not replace existing files);
4. best-effort directory sync.

Temporary files left by a crash (`.*.tmp-*`) are removed on the next open. The
directory is scanned with an entry cap; only lowercase 64-hex `.c` names are
considered.

## Eviction

The store is bounded by both entry count and total bytes (default 512 entries /
64 MiB). Every hit refreshes an in-memory logical clock. Eviction repeatedly
removes the least-recently-used entry, breaking ties by key, until both limits
hold. On restart, file modification times provide the initial LRU order. The
newly written entry is protected while other victims exist, but is refused when
it cannot fit within the configured byte limit.

`entries` in the ledger is the current tracked count; `bytes` includes file
overhead for persistent entries. Evictions delete files immediately.

## Integrity scan

`Cache::verify_all` (Studio: **Verify integrity**) reads every tracked entry,
checks the checksum and decodes the payload, removes failures and returns
`{checked, valid, corrupt, removed}`. This does not consult the graph and does
not recompute.

## Sharing and concurrency

The format is portable across sessions and processes. Weave itself assumes one
studio process per cache directory at a time. Atomic rename prevents torn
entries, but two processes do not coordinate LRU metadata. Running multiple
writers against the same directory is unsupported; point `WEAVE_CACHE_DIR` at
separate directories or use a memory cache.

## Format changes

Bump `CACHE_FORMAT_VERSION` for any change to key derivation, entry layout or
value encoding. Old entries then fail the version/key path and are recomputed.
There is no migration. The cache is a performance optimization, never an oracle.
