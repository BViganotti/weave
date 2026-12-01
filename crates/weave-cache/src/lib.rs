//! Weave's content-addressed cache.
//!
//! Values are addressed by a key derived from a pure recipe and the canonical
//! values it reads. The store can be memory-only or backed by a directory of
//! self-validating files. Corrupt entries are never returned as hits.

#![forbid(unsafe_code)]

pub mod evict;
pub mod hash;
pub mod store;

pub use evict::{Lru, LruEntry};
pub use hash::{sha256, Hash, Hasher};
pub use store::{
    key_for, key_for_owned, Cache, CacheConfig, CacheEntryInfo, CacheStats, Lookup, VerifyReport,
};

/// Cache format version. Bump when the entry encoding or key derivation changes.
pub const CACHE_FORMAT_VERSION: u8 = 1;
