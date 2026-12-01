//! Deterministic LRU accounting.
//!
//! Cache entries are bounded by both count and bytes. Eviction order is least
//! recently used, with the content hash as a deterministic tie-breaker. The LRU
//! map is metadata only; it never holds values.

use crate::hash::Hash;
use std::collections::BTreeMap;

/// One tracked entry.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LruEntry {
    /// Content hash.
    pub key: Hash,
    /// Stored size in bytes (including file overhead for persistent entries).
    pub bytes: usize,
    /// Logical access clock.
    pub last_used: u64,
}

/// Least-recently-used bookkeeping.
#[derive(Clone, Debug, Default)]
pub struct Lru {
    clock: u64,
    entries: BTreeMap<Hash, (u64, usize)>,
}

impl Lru {
    /// Empty LRU.
    pub fn new() -> Self {
        Lru::default()
    }

    /// Number of tracked entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// True when empty.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Total tracked bytes.
    pub fn bytes(&self) -> usize {
        self.entries.values().map(|(_, bytes)| *bytes).sum()
    }

    /// True when the key is tracked.
    pub fn contains(&self, key: Hash) -> bool {
        self.entries.contains_key(&key)
    }

    /// Mark a key as most recently used, inserting or resizing it.
    pub fn touch(&mut self, key: Hash, bytes: usize) {
        self.clock = self.clock.saturating_add(1);
        self.entries.insert(key, (self.clock, bytes));
    }

    /// Insert at a restored logical clock (used when scanning a directory).
    pub fn touch_at(&mut self, key: Hash, bytes: usize, last_used: u64) {
        self.clock = self.clock.max(last_used);
        self.entries.insert(key, (last_used, bytes));
    }

    /// Remove a key, returning its size when present.
    pub fn remove(&mut self, key: Hash) -> Option<usize> {
        self.entries.remove(&key).map(|(_, bytes)| bytes)
    }

    /// Current logical clock.
    pub fn clock(&self) -> u64 {
        self.clock
    }

    /// Set the clock ahead of restored metadata.
    pub fn observe_clock(&mut self, value: u64) {
        self.clock = self.clock.max(value);
    }

    /// Entries sorted by key, for deterministic ledgers and tests.
    pub fn list(&self) -> Vec<LruEntry> {
        self.entries
            .iter()
            .map(|(key, (last_used, bytes))| LruEntry {
                key: *key,
                bytes: *bytes,
                last_used: *last_used,
            })
            .collect()
    }

    /// Choose victims until both limits are met. `keep` is protected while other
    /// victims exist; if it alone still violates the limits it is returned too.
    pub fn evict(&mut self, max_entries: usize, max_bytes: usize, keep: Option<Hash>) -> Vec<Hash> {
        let mut victims = Vec::new();
        loop {
            if self.entries.len() <= max_entries && self.bytes() <= max_bytes {
                break;
            }
            let victim = self
                .entries
                .iter()
                .filter(|(key, _)| Some(**key) != keep)
                .min_by_key(|(key, (used, _))| (*used, **key))
                .map(|(key, _)| *key);
            match victim {
                Some(key) => {
                    self.entries.remove(&key);
                    victims.push(key);
                }
                None => {
                    // Only `keep` remains. Store it only if count permits.
                    if self.entries.len() > max_entries {
                        if let Some(key) = keep {
                            self.entries.remove(&key);
                            victims.push(key);
                        }
                    }
                    break;
                }
            }
        }
        victims
    }

    /// Clear all metadata.
    pub fn clear(&mut self) {
        self.entries.clear();
        self.clock = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hash(n: u8) -> Hash {
        let mut bytes = [0u8; 32];
        bytes[0] = n;
        Hash::from_bytes(bytes)
    }

    #[test]
    fn evicts_least_recently_used() {
        let mut lru = Lru::new();
        lru.touch(hash(1), 10);
        lru.touch(hash(2), 10);
        lru.touch(hash(3), 10);
        lru.touch(hash(1), 10);
        let victims = lru.evict(2, 1000, None);
        assert_eq!(victims, vec![hash(2)]);
        assert_eq!(lru.len(), 2);
    }

    #[test]
    fn evicts_by_bytes() {
        let mut lru = Lru::new();
        lru.touch(hash(1), 40);
        lru.touch(hash(2), 40);
        lru.touch(hash(3), 40);
        let victims = lru.evict(10, 70, None);
        assert_eq!(victims, vec![hash(1), hash(2)]);
        assert!(lru.bytes() <= 70);
    }

    #[test]
    fn protects_the_entry_being_written() {
        let mut lru = Lru::new();
        lru.touch(hash(1), 10);
        lru.touch(hash(2), 10);
        let victims = lru.evict(1, 1000, Some(hash(2)));
        assert_eq!(victims, vec![hash(1)]);
        assert!(lru.contains(hash(2)));
    }

    #[test]
    fn deterministic_tie_break() {
        let mut lru = Lru::new();
        lru.entries.insert(hash(9), (1, 10));
        lru.entries.insert(hash(3), (1, 10));
        let victims = lru.evict(1, 1000, None);
        assert_eq!(victims, vec![hash(3)]);
    }

    #[test]
    fn zero_entry_limit_still_keeps_one_or_evicts_keep() {
        let mut lru = Lru::new();
        lru.touch(hash(1), 10);
        let victims = lru.evict(0, 1000, Some(hash(1)));
        assert_eq!(victims, vec![hash(1)]);
        assert!(lru.is_empty());
    }
}
