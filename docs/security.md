# Security model

Weave is a local developer tool. Its security goal is modest and explicit: keep
a loopback workbench private from other web origins and from malformed network
input, and never execute external code. It is not a multi-user service and does
not protect against a hostile local user who can read the process memory or the
cache directory.

## Binding and authentication

* The listener binds only to `127.0.0.1`; there is no configuration to expose a
  wildcard interface.
* A 256-bit random token is generated at startup from `/dev/urandom` where
  available, with a `RandomState`/time/pid fallback hashed through SHA-256.
* The token is accepted as `Authorization: Bearer`, `X-Weave-Token`, a `token`
  query parameter (SSE) or the `weave_token` cookie. Comparison is constant-time
  over equal lengths.
* Opening `/` with a valid token sets `weave_token=...; HttpOnly; SameSite=Strict;
  Path=/; Max-Age=86400`. Thus the browser can authenticate subresources and the
  SSE stream without exposing the token to JavaScript storage.
* The launch URL contains the token, so screenshots and shell history can leak
  it. It is scoped to one running process and is invalid after restart. Use
  `WEAVE_TOKEN` only for scripted tests.

## Request origin checks

* **Host** must be `127.0.0.1:<port>`, `localhost:<port>`, `127.0.0.1` or
  `localhost`. DNS rebinding to a non-loopback host name is rejected.
* **Origin**, when present, must be the exact loopback origin for this port.
  Cross-site POSTs are rejected even if a browser somehow attaches credentials.
* Cookies are `SameSite=Strict` and `HttpOnly`.
* There is no CORS opt-in; the API is same-origin only.

## Untrusted bytes

Every parser has hard limits and returns typed errors:

| Surface | Bound |
|---|---|
| request line | 8 KiB |
| headers | 16 KiB, 128 fields |
| body | 1 MiB |
| JSON depth | 48 |
| JSON nodes | 100,000 |
| string in JSON/value | 1 MiB |
| blob | 1 MiB |
| list | 4,096 items |
| value nesting | 32 |
| graph nodes | 4,096 |
| inputs per node | 128 |
| transaction ops | 256 |

Methods are restricted to GET and POST. Chunked request bodies and unsupported
HTTP versions are rejected. HTTP response headers are internal and cannot be
injected by data. Static assets are fixed byte slices compiled into the binary.
No request path is used as a filesystem path, so traversal is not possible.

## Browser hardening

Responses include:

* `Content-Security-Policy: default-src 'self'; script-src 'self';
  style-src 'self'; img-src 'self' data:; connect-src 'self'; base-uri 'none';
  frame-ancestors 'none'; form-action 'none'`
* `X-Content-Type-Options: nosniff`
* `X-Frame-Options: DENY`
* `Referrer-Policy: no-referrer`
* `Cache-Control: no-store`

The UI has no inline scripts, inline styles, CDN links, external fonts or
third-party JavaScript. The only network traffic is same-origin fetch/SSE.

## Resource and denial-of-service posture

The connection count is capped at 64; excess connections receive 503. SSE
observers are capped at 128 with 256 queued events each. The graph total value
budget is 64 MiB. Cache entry count and byte limits are enforced. A slow client
has a 5-second read timeout and a 10-second write timeout. SSE streams end after
one hour. These bounds make a local accidental runaway expensive but not
unbounded.

## Out of scope

* A local process with the same user privileges can read the token, attach a
  debugger, modify cache files or call the API. The token is not a defense
  against the same user.
* Cache files are checksummed against accidental corruption, not signed against
  deliberate forgery. A malicious writer can replace entries with values whose
  key it also controls; the engine still validates the encoded value but cannot
  know whether the writer is authorized.
* Multi-process cache coordination is unsupported.
* TLS is not provided. Traffic stays on loopback.
* There is no authentication of individual users, no audit log and no
  multi-tenant isolation.

The safe deployment is one trusted local user running one Studio process against
a private cache directory.
