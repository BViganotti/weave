//! Bounded resource limits shared by every layer.
//!
//! Every parser and every graph operation checks these limits. Limits are
//! intentionally generous for an interactive developer tool and deliberately
//! small enough that a malformed request cannot exhaust memory or stack.

/// Maximum number of live nodes in one graph.
pub const MAX_NODES: usize = 4096;
/// Maximum label length in bytes.
pub const MAX_LABEL_LEN: usize = 128;
/// Maximum number of declared inputs for one node.
pub const MAX_INPUTS: usize = 128;
/// Maximum number of operations in one transaction.
pub const MAX_TX_OPS: usize = 256;
/// Maximum number of string bytes inside a value.
pub const MAX_STRING_LEN: usize = 1 << 20;
/// Maximum number of bytes in a blob value.
pub const MAX_BLOB_LEN: usize = 1 << 20;
/// Maximum number of elements in a list value.
pub const MAX_LIST_LEN: usize = 4096;
/// Maximum nesting of list values.
pub const MAX_VALUE_DEPTH: usize = 32;
/// Maximum canonical encoding of one value.
pub const MAX_ENCODED_VALUE: usize = 4 << 20;
/// Maximum derived value in bytes (sum of string and blob payloads).
pub const MAX_VALUE_BYTES: usize = 8 << 20;
/// Maximum total bytes of all node values in one graph.
pub const MAX_GRAPH_VALUE_BYTES: usize = 64 << 20;
/// Bounded report history kept by the engine and studio.
pub const MAX_REPORT_HISTORY: usize = 64;
/// Maximum size of an HTTP request body handled by Studio.
pub const MAX_HTTP_BODY: usize = 1 << 20;
/// Maximum size of HTTP request headers handled by Studio.
pub const MAX_HTTP_HEADERS: usize = 16 << 10;
/// Maximum JSON nesting accepted by Studio.
pub const MAX_JSON_DEPTH: usize = 48;
/// Maximum number of JSON nodes accepted by one request.
pub const MAX_JSON_NODES: usize = 100_000;
/// Maximum number of concurrent HTTP connections.
pub const MAX_HTTP_CONNECTIONS: usize = 64;
/// Maximum number of live observers.
pub const MAX_OBSERVERS: usize = 128;
/// Maximum queued events per observer.
pub const MAX_OBSERVER_EVENTS: usize = 256;
/// Maximum number of live queries.
pub const MAX_QUERIES: usize = 64;
/// Maximum length of a query name.
pub const MAX_QUERY_NAME: usize = 64;
/// Maximum cache entry payload.
pub const MAX_CACHE_VALUE: usize = 4 << 20;
/// Default number of persistent cache files.
pub const DEFAULT_CACHE_ENTRIES: usize = 512;
/// Default persistent cache size in bytes.
pub const DEFAULT_CACHE_BYTES: usize = 64 << 20;
