# Security policy

Weave is a local-only developer tool. Please report vulnerabilities privately to
the maintainer rather than opening a public issue with an exploit.

## Supported versions

The current release line is v0.1.x. The cache is disposable and security fixes
may invalidate it; this is documented behavior.

## Threat model (summary)

In scope:

* loopback HTTP parsing and resource bounds;
* token, cookie, Host and Origin policy;
* CSP and absence of external assets;
* cache entry checksum and decode validation;
* panic-free malformed JSON, values, transactions and graphs.

Out of scope:

* a hostile local process with the same user privileges (it can read files,
  attach a debugger or call the API);
* multi-user or remote deployment (the server refuses non-loopback binding);
* TLS;
* deliberate cache forgery by a local writer (checksums detect corruption, not
  authorship);
* multi-process cache coordination.

## Reporting

Include the affected version/commit, platform, a minimal reproducer, and whether
the issue is reachable without the auth token. Do not include a live token from
your own session.

## Hardening expectations

The server binds only `127.0.0.1`, generates a per-process token, rejects
foreign Host/Origin values, sets Strict HttpOnly cookies, emits a restrictive
CSP, caps every request field and refuses chunked bodies. Do not weaken these
without updating `docs/security.md` and its tests.
