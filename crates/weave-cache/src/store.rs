//! Content-addressed store with optional disk persistence.
//!
//! Persistence format (all integers little-endian):
//!
//! ```text
//! magic "WVCE" (4) | version (1) | key (32) | payload length u32 (4)
//! payload (canonical value encoding) | checksum sha256(everything above) (32)
//! ```
//!
//! Files are named `<lowercase hex key>.c`. Every read checks the magic, the
//! version, the embedded key against the requested key, the exact length and the
//! checksum before decoding. A single invalid byte turns the entry into a
//! reported corruption, never a hit.

use crate::evict::Lru;
use crate::hash::{sha256, Hash, Hasher};
use crate::CACHE_FORMAT_VERSION;
use std::collections::BTreeMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use weave_core::codec::{decode_value, encode_value};
use weave_core::error::{Error, ErrorKind, Result};
use weave_core::limits::{MAX_CACHE_VALUE, MAX_LIST_LEN};
use weave_core::node::Recipe;
use weave_core::value::Value;

/// Magic bytes at the start of every persistent entry.
pub const CACHE_MAGIC: [u8; 4] = *b"WVCE";
/// Fixed entry overhead: magic + version + key + length + checksum.
pub const ENTRY_OVERHEAD: usize = 4 + 1 + 32 + 4 + 32;
/// Hard cap on a persistent entry file.
pub const MAX_ENTRY_FILE: usize = MAX_CACHE_VALUE + ENTRY_OVERHEAD;
/// Hard cap on configured entry count.
pub const MAX_CONFIG_ENTRIES: usize = 100_000;
/// Hard cap on configured cache bytes (8 GiB).
pub const MAX_CONFIG_BYTES: usize = 8 * 1024 * 1024 * 1024;
/// Domain separator for cache keys.
const KEY_DOMAIN: &[u8] = b"weave.cache.key.v1";

/// Cache limits and backing directory.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CacheConfig {
    /// `None` for an in-memory cache, `Some` for persistence.
    pub dir: Option<PathBuf>,
    /// Maximum number of entries.
    pub max_entries: usize,
    /// Maximum total bytes.
    pub max_bytes: usize,
}

impl Default for CacheConfig {
    fn default() -> Self {
        CacheConfig {
            dir: None,
            max_entries: weave_core::limits::DEFAULT_CACHE_ENTRIES,
            max_bytes: weave_core::limits::DEFAULT_CACHE_BYTES,
        }
    }
}

impl CacheConfig {
    /// In-memory cache with default limits.
    pub fn memory() -> Self {
        CacheConfig::default()
    }

    /// Persistent cache at `dir` with default limits.
    pub fn persistent(dir: impl Into<PathBuf>) -> Self {
        CacheConfig {
            dir: Some(dir.into()),
            ..CacheConfig::default()
        }
    }

    /// Override limits.
    pub fn with_limits(mut self, max_entries: usize, max_bytes: usize) -> Self {
        self.max_entries = max_entries;
        self.max_bytes = max_bytes;
        self
    }

    fn sanitized(&self) -> (usize, usize) {
        (
            self.max_entries.min(MAX_CONFIG_ENTRIES),
            self.max_bytes.min(MAX_CONFIG_BYTES),
        )
    }
}

/// Result of a cache lookup.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Lookup {
    /// A verified, decoded value.
    Hit(Value),
    /// No entry exists.
    Miss,
    /// An entry existed but failed validation and was removed.
    Corrupt,
}

/// One entry as shown in the Studio ledger.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CacheEntryInfo {
    /// Content key.
    pub key: Hash,
    /// File size on disk, or encoded size in memory.
    pub bytes: usize,
    /// Logical last-used clock.
    pub last_used: u64,
}

/// Lifetime counters plus current occupancy.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    /// Successful lookups.
    pub hits: u64,
    /// Clean misses.
    pub misses: u64,
    /// Failed integrity checks.
    pub corrupt: u64,
    /// Successful stores.
    pub puts: u64,
    /// Entries evicted.
    pub evictions: u64,
    /// I/O failures (treated as misses for reads).
    pub io_errors: u64,
    /// Values rejected because they would not fit.
    pub rejected: u64,
    /// Current entry count.
    pub entries: usize,
    /// Current tracked bytes.
    pub bytes: usize,
}

/// Result of an integrity scan.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct VerifyReport {
    /// Entries inspected.
    pub checked: usize,
    /// Entries that passed.
    pub valid: usize,
    /// Entries that failed (including vanished files).
    pub corrupt: usize,
    /// Entries removed from the store.
    pub removed: usize,
}

#[derive(Clone, Copy, Debug, Default)]
struct Counters {
    hits: u64,
    misses: u64,
    corrupt: u64,
    puts: u64,
    evictions: u64,
    io_errors: u64,
    rejected: u64,
}

/// A bounded cache. All operations are synchronous and single-threaded; the
/// engine wraps it in whatever synchronization its host needs.
pub struct Cache {
    config: CacheConfig,
    lru: Lru,
    memory: BTreeMap<Hash, Vec<u8>>,
    counters: Counters,
    temp_counter: u64,
}

impl Cache {
    /// Open a cache. Persistent directories are created when missing; stale
    /// temporary files are removed and entries are bounded to the config.
    pub fn open(config: CacheConfig) -> Result<Self> {
        let (max_entries, max_bytes) = config.sanitized();
        let config = CacheConfig {
            dir: config.dir,
            max_entries,
            max_bytes,
        };
        let mut cache = Cache {
            config,
            lru: Lru::new(),
            memory: BTreeMap::new(),
            counters: Counters::default(),
            temp_counter: 0,
        };
        if let Some(dir) = cache.config.dir.clone() {
            fs::create_dir_all(&dir).map_err(|err| {
                Error::new(
                    ErrorKind::Io,
                    format!("cannot create cache directory {}: {err}", dir.display()),
                )
            })?;
            cache.scan_directory(&dir)?;
            let victims = cache
                .lru
                .evict(cache.config.max_entries, cache.config.max_bytes, None);
            for key in victims {
                cache.remove_persistent_file(key);
                cache.counters.evictions = cache.counters.evictions.saturating_add(1);
            }
        }
        Ok(cache)
    }

    /// In-memory cache with default limits.
    pub fn memory() -> Result<Self> {
        Cache::open(CacheConfig::memory())
    }

    /// Persistent cache with default limits.
    pub fn persistent(dir: impl Into<PathBuf>) -> Result<Self> {
        Cache::open(CacheConfig::persistent(dir))
    }

    /// Effective config.
    pub fn config(&self) -> &CacheConfig {
        &self.config
    }

    /// True when backed by a directory.
    pub fn is_persistent(&self) -> bool {
        self.config.dir.is_some()
    }

    /// Current counters and occupancy.
    pub fn stats(&self) -> CacheStats {
        CacheStats {
            hits: self.counters.hits,
            misses: self.counters.misses,
            corrupt: self.counters.corrupt,
            puts: self.counters.puts,
            evictions: self.counters.evictions,
            io_errors: self.counters.io_errors,
            rejected: self.counters.rejected,
            entries: self.lru.len(),
            bytes: self.lru.bytes(),
        }
    }

    /// Ledger entries in key order.
    pub fn entries(&self) -> Vec<CacheEntryInfo> {
        self.lru
            .list()
            .into_iter()
            .map(|entry| CacheEntryInfo {
                key: entry.key,
                bytes: entry.bytes,
                last_used: entry.last_used,
            })
            .collect()
    }

    /// Look up a key.
    pub fn get(&mut self, key: Hash) -> Lookup {
        if self.config.dir.is_none() {
            let decoded = self
                .memory
                .get(&key)
                .map(|bytes| (bytes.len(), decode_value(bytes)));
            return match decoded {
                Some((len, Ok(value))) => {
                    self.counters.hits = self.counters.hits.saturating_add(1);
                    self.lru.touch(key, len);
                    Lookup::Hit(value)
                }
                Some((_, Err(_))) => {
                    self.memory.remove(&key);
                    self.lru.remove(key);
                    self.counters.corrupt = self.counters.corrupt.saturating_add(1);
                    Lookup::Corrupt
                }
                None => {
                    self.counters.misses = self.counters.misses.saturating_add(1);
                    Lookup::Miss
                }
            };
        }

        let path = self.path_for(key);
        let metadata = match fs::metadata(&path) {
            Ok(metadata) => metadata,
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                self.lru.remove(key);
                self.counters.misses = self.counters.misses.saturating_add(1);
                return Lookup::Miss;
            }
            Err(_) => {
                self.counters.io_errors = self.counters.io_errors.saturating_add(1);
                self.counters.misses = self.counters.misses.saturating_add(1);
                return Lookup::Miss;
            }
        };
        let size = metadata.len();
        if size > MAX_ENTRY_FILE as u64 || size < ENTRY_OVERHEAD as u64 {
            return self.corrupt_persistent(key);
        }
        let bytes = match fs::read(&path) {
            Ok(bytes) => bytes,
            Err(_) => {
                self.counters.io_errors = self.counters.io_errors.saturating_add(1);
                self.counters.misses = self.counters.misses.saturating_add(1);
                return Lookup::Miss;
            }
        };
        match verify_entry(&bytes, key) {
            Ok(payload) => match decode_value(payload) {
                Ok(value) => {
                    self.counters.hits = self.counters.hits.saturating_add(1);
                    self.lru.touch(key, bytes.len());
                    Lookup::Hit(value)
                }
                Err(_) => self.corrupt_persistent(key),
            },
            Err(_) => self.corrupt_persistent(key),
        }
    }

    /// Store a value under a key. Returns `false` when the value cannot fit.
    pub fn put(&mut self, key: Hash, value: &Value) -> Result<bool> {
        value.validate()?;
        let payload = encode_value(value)?;
        let payload_len = payload.len();
        if self.config.max_entries == 0 || payload_len + ENTRY_OVERHEAD > self.config.max_bytes {
            self.counters.rejected = self.counters.rejected.saturating_add(1);
            return Ok(false);
        }
        if self.config.dir.is_none() {
            if payload_len > self.config.max_bytes {
                self.counters.rejected = self.counters.rejected.saturating_add(1);
                return Ok(false);
            }
            self.memory.insert(key, payload);
            self.lru.touch(key, payload_len);
            self.counters.puts = self.counters.puts.saturating_add(1);
            let victims = self
                .lru
                .evict(self.config.max_entries, self.config.max_bytes, Some(key));
            for victim in victims {
                self.memory.remove(&victim);
                self.counters.evictions = self.counters.evictions.saturating_add(1);
            }
            return Ok(true);
        }

        let file_bytes = self.encode_file(key, &payload)?;
        if file_bytes.len() > self.config.max_bytes {
            self.counters.rejected = self.counters.rejected.saturating_add(1);
            return Ok(false);
        }
        self.write_atomic(key, &file_bytes)?;
        self.lru.touch(key, file_bytes.len());
        self.counters.puts = self.counters.puts.saturating_add(1);
        let victims = self
            .lru
            .evict(self.config.max_entries, self.config.max_bytes, Some(key));
        for victim in victims {
            self.remove_persistent_file(victim);
            self.counters.evictions = self.counters.evictions.saturating_add(1);
        }
        Ok(true)
    }

    /// Remove one entry.
    pub fn remove(&mut self, key: Hash) -> bool {
        let tracked = self.lru.remove(key).is_some();
        if self.memory.remove(&key).is_some() {
            return true;
        }
        if tracked {
            let path = self.path_for(key);
            let removed = fs::remove_file(&path).is_ok();
            if !removed {
                self.counters.io_errors = self.counters.io_errors.saturating_add(1);
            }
            return removed;
        }
        false
    }

    /// Remove every entry. Returns the number removed.
    pub fn clear(&mut self) -> usize {
        let entries = self.lru.list();
        let mut removed = 0;
        for entry in &entries {
            if self.memory.remove(&entry.key).is_some() {
                removed += 1;
            }
            if self.config.dir.is_some() && fs::remove_file(self.path_for(entry.key)).is_ok() {
                removed += 1;
            }
        }
        self.lru.clear();
        removed
    }

    /// Verify every entry's checksum and value encoding, removing bad ones.
    pub fn verify_all(&mut self) -> VerifyReport {
        let entries = self.lru.list();
        let mut report = VerifyReport::default();
        for entry in entries {
            report.checked += 1;
            let valid = if self.config.dir.is_some() {
                match fs::read(self.path_for(entry.key)) {
                    Ok(bytes) => verify_entry(&bytes, entry.key)
                        .and_then(|payload| decode_value(payload))
                        .is_ok(),
                    Err(_) => false,
                }
            } else {
                self.memory
                    .get(&entry.key)
                    .map(|bytes| decode_value(bytes).is_ok())
                    .unwrap_or(false)
            };
            if valid {
                report.valid += 1;
            } else {
                report.corrupt += 1;
                self.memory.remove(&entry.key);
                if self.config.dir.is_some() {
                    let _ = fs::remove_file(self.path_for(entry.key));
                }
                self.lru.remove(entry.key);
                report.removed += 1;
                self.counters.corrupt = self.counters.corrupt.saturating_add(1);
            }
        }
        report
    }

    fn corrupt_persistent(&mut self, key: Hash) -> Lookup {
        self.counters.corrupt = self.counters.corrupt.saturating_add(1);
        self.lru.remove(key);
        let _ = fs::remove_file(self.path_for(key));
        Lookup::Corrupt
    }

    fn path_for(&self, key: Hash) -> PathBuf {
        match &self.config.dir {
            Some(dir) => dir.join(format!("{}.c", key.to_hex())),
            None => PathBuf::new(),
        }
    }

    fn remove_persistent_file(&mut self, key: Hash) {
        let path = self.path_for(key);
        if fs::remove_file(path).is_err() {
            // Missing files are not an error during eviction.
        }
    }

    fn encode_file(&self, key: Hash, payload: &[u8]) -> Result<Vec<u8>> {
        let payload_len = u32::try_from(payload.len())
            .map_err(|_| Error::new(ErrorKind::Limit, "cache payload too large"))?;
        let mut out = Vec::with_capacity(ENTRY_OVERHEAD + payload.len());
        out.extend_from_slice(&CACHE_MAGIC);
        out.push(CACHE_FORMAT_VERSION);
        out.extend_from_slice(key.as_bytes());
        out.extend_from_slice(&payload_len.to_le_bytes());
        out.extend_from_slice(payload);
        let checksum = sha256(&out);
        out.extend_from_slice(checksum.as_bytes());
        Ok(out)
    }

    fn write_atomic(&mut self, key: Hash, bytes: &[u8]) -> Result<()> {
        let dir = self
            .config
            .dir
            .clone()
            .ok_or_else(|| Error::new(ErrorKind::Io, "persistent cache has no directory"))?;
        let mut temp = None;
        for _ in 0..32 {
            self.temp_counter = self.temp_counter.wrapping_add(1);
            let path = dir.join(format!(
                ".tmp-{}-{}-{}",
                std::process::id(),
                self.temp_counter,
                &key.to_hex()[..8]
            ));
            match OpenOptions::new().write(true).create_new(true).open(&path) {
                Ok(mut file) => {
                    let result = (|| {
                        file.write_all(bytes)?;
                        file.sync_all()?;
                        Ok::<(), std::io::Error>(())
                    })();
                    drop(file);
                    if let Err(err) = result {
                        let _ = fs::remove_file(&path);
                        return Err(Error::new(
                            ErrorKind::Io,
                            format!("cache write failed: {err}"),
                        ));
                    }
                    temp = Some(path);
                    break;
                }
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => {
                    return Err(Error::new(
                        ErrorKind::Io,
                        format!("cache temp file failed: {err}"),
                    ));
                }
            }
        }
        let temp = temp.ok_or_else(|| {
            Error::new(
                ErrorKind::Io,
                "cache could not allocate a temporary file name",
            )
        })?;
        let target = self.path_for(key);
        if let Err(first) = fs::rename(&temp, &target) {
            // Windows does not replace existing files; retry after removing.
            if target.exists() {
                let _ = fs::remove_file(&target);
                if let Err(second) = fs::rename(&temp, &target) {
                    let _ = fs::remove_file(&temp);
                    return Err(Error::new(
                        ErrorKind::Io,
                        format!("cache rename failed: {second}"),
                    ));
                }
            } else {
                let _ = fs::remove_file(&temp);
                return Err(Error::new(
                    ErrorKind::Io,
                    format!("cache rename failed: {first}"),
                ));
            }
        }
        // Best-effort directory durability. Not all platforms allow opening a
        // directory; failure here does not invalidate the completed rename.
        if let Ok(dir_file) = File::open(&dir) {
            let _ = dir_file.sync_all();
        }
        Ok(())
    }

    fn scan_directory(&mut self, dir: &Path) -> Result<()> {
        let mut found: Vec<(u64, String, u64, Hash)> = Vec::new();
        let mut scanned = 0usize;
        let reader = fs::read_dir(dir).map_err(|err| {
            Error::new(
                ErrorKind::Io,
                format!("cannot read cache directory {}: {err}", dir.display()),
            )
        })?;
        for entry in reader {
            scanned += 1;
            if scanned > 200_000 {
                return Err(Error::new(
                    ErrorKind::Limit,
                    "cache directory contains too many files",
                ));
            }
            let entry = match entry {
                Ok(entry) => entry,
                Err(_) => {
                    self.counters.io_errors = self.counters.io_errors.saturating_add(1);
                    continue;
                }
            };
            let name = entry.file_name();
            let name = match name.to_str() {
                Some(name) => name.to_string(),
                None => continue,
            };
            if name.starts_with(".tmp-") {
                let _ = fs::remove_file(entry.path());
                continue;
            }
            let key = match parse_entry_name(&name) {
                Some(key) => key,
                None => continue,
            };
            let metadata = match entry.metadata() {
                Ok(metadata) => metadata,
                Err(_) => continue,
            };
            if !metadata.is_file() {
                continue;
            }
            let size = metadata.len();
            if size > MAX_ENTRY_FILE as u64 || size < ENTRY_OVERHEAD as u64 {
                let _ = fs::remove_file(entry.path());
                self.counters.corrupt = self.counters.corrupt.saturating_add(1);
                continue;
            }
            let stamp = metadata
                .modified()
                .ok()
                .and_then(|time| time.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|duration| {
                    duration
                        .as_secs()
                        .saturating_mul(1_000_000_000)
                        .saturating_add(u64::from(duration.subsec_nanos()))
                })
                .unwrap_or(0);
            found.push((stamp, name, size, key));
        }
        found.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        for (index, (_, _, size, key)) in found.into_iter().enumerate() {
            self.lru
                .touch_at(key, size as usize, (index as u64).saturating_add(1));
        }
        Ok(())
    }
}

fn parse_entry_name(name: &str) -> Option<Hash> {
    let stem = name.strip_suffix(".c")?;
    if stem.len() != 64 {
        return None;
    }
    if !stem
        .bytes()
        .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    {
        return None;
    }
    Hash::parse_hex(stem)
}

fn verify_entry<'a>(bytes: &'a [u8], expected: Hash) -> Result<&'a [u8]> {
    if bytes.len() < ENTRY_OVERHEAD {
        return Err(Error::new(ErrorKind::Corrupt, "cache entry is truncated"));
    }
    if bytes[..4] != CACHE_MAGIC {
        return Err(Error::new(ErrorKind::Corrupt, "cache magic mismatch"));
    }
    if bytes[4] != CACHE_FORMAT_VERSION {
        return Err(Error::new(
            ErrorKind::Corrupt,
            format!("unsupported cache version {}", bytes[4]),
        ));
    }
    let mut key_bytes = [0u8; 32];
    key_bytes.copy_from_slice(&bytes[5..37]);
    if Hash::from_bytes(key_bytes) != expected {
        return Err(Error::new(ErrorKind::Corrupt, "cache key mismatch"));
    }
    let mut len_bytes = [0u8; 4];
    len_bytes.copy_from_slice(&bytes[37..41]);
    let payload_len = u32::from_le_bytes(len_bytes) as usize;
    if payload_len > MAX_CACHE_VALUE {
        return Err(Error::new(ErrorKind::Limit, "cache payload too large"));
    }
    let expected_len = ENTRY_OVERHEAD
        .checked_add(payload_len)
        .ok_or_else(|| Error::new(ErrorKind::Corrupt, "cache length overflow"))?;
    if bytes.len() != expected_len {
        return Err(Error::new(ErrorKind::Corrupt, "cache length mismatch"));
    }
    let (signed, checksum) = bytes.split_at(expected_len - 32);
    let actual = sha256(signed);
    if actual.as_bytes()[..] != checksum[..] {
        return Err(Error::new(ErrorKind::Corrupt, "cache checksum mismatch"));
    }
    Ok(&bytes[41..41 + payload_len])
}

/// Derive the content key for a recipe and the canonical values it reads.
///
/// Labels, node ids, timestamps and cache location are deliberately excluded:
/// identical computations share entries across graphs and sessions.
pub fn key_for(recipe: Recipe, values: &[&Value]) -> Result<Hash> {
    if values.len() > MAX_LIST_LEN {
        return Err(Error::new(ErrorKind::Limit, "too many cache key values"));
    }
    let mut hasher = Hasher::new();
    hasher.update(KEY_DOMAIN);
    hasher.update(&[CACHE_FORMAT_VERSION]);
    let name = recipe.name().as_bytes();
    hasher.update(&(name.len() as u32).to_le_bytes());
    hasher.update(name);
    hasher.update(&(values.len() as u32).to_le_bytes());
    for value in values {
        let encoded = encode_value(value)?;
        hasher.update(&(encoded.len() as u32).to_le_bytes());
        hasher.update(&encoded);
    }
    Ok(hasher.finish())
}

/// Convenience for tests and tooling: key from one recipe and owned values.
pub fn key_for_owned(recipe: Recipe, values: &[Value]) -> Result<Hash> {
    let refs: Vec<&Value> = values.iter().collect();
    key_for(recipe, &refs)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static COUNTER: AtomicU64 = AtomicU64::new(0);

    struct TempDir(PathBuf);
    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn temp_dir(tag: &str) -> TempDir {
        let nonce = COUNTER.fetch_add(1, Ordering::Relaxed);
        let stamp = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "weave-cache-test-{tag}-{}-{stamp}-{nonce}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        TempDir(path)
    }

    fn key(n: i64) -> Hash {
        key_for_owned(Recipe::Add, &[Value::Int(n)]).unwrap()
    }

    #[test]
    fn memory_hit_miss_and_stats() {
        let mut cache = Cache::memory().unwrap();
        assert_eq!(cache.get(key(1)), Lookup::Miss);
        assert!(cache.put(key(2), &Value::Int(42)).unwrap());
        assert_eq!(cache.get(key(2)), Lookup::Hit(Value::Int(42)));
        assert_eq!(cache.get(key(2)), Lookup::Hit(Value::Int(42)));
        let stats = cache.stats();
        assert_eq!(stats.hits, 2);
        assert_eq!(stats.misses, 1);
        assert_eq!(stats.puts, 1);
        assert_eq!(stats.entries, 1);
    }

    #[test]
    fn keys_are_content_addressed() {
        let a = key_for_owned(Recipe::Add, &[Value::Int(1), Value::Int(2)]).unwrap();
        let b = key_for_owned(Recipe::Add, &[Value::Int(1), Value::Int(2)]).unwrap();
        let c = key_for_owned(Recipe::Add, &[Value::Int(1), Value::Int(3)]).unwrap();
        let d = key_for_owned(Recipe::Mul, &[Value::Int(1), Value::Int(2)]).unwrap();
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert_ne!(a, d);
    }

    #[test]
    fn persistent_survives_reopen() {
        let dir = temp_dir("reopen");
        let k = key(3);
        {
            let mut cache = Cache::persistent(dir.0.clone()).unwrap();
            assert!(cache.put(k, &Value::Str("persisted".into())).unwrap());
        }
        let mut cache = Cache::persistent(dir.0.clone()).unwrap();
        assert_eq!(cache.get(k), Lookup::Hit(Value::Str("persisted".into())));
        assert_eq!(cache.stats().entries, 1);
    }

    #[test]
    fn corrupt_checksum_is_rejected_and_removed() {
        let dir = temp_dir("checksum");
        let k = key(4);
        let mut cache = Cache::persistent(dir.0.clone()).unwrap();
        cache.put(k, &Value::Int(99)).unwrap();
        let path = dir.0.join(format!("{}.c", k.to_hex()));
        let mut bytes = fs::read(&path).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xff;
        fs::write(&path, &bytes).unwrap();
        let mut cache = Cache::persistent(dir.0.clone()).unwrap();
        assert_eq!(cache.get(k), Lookup::Corrupt);
        assert_eq!(cache.stats().corrupt, 1);
        assert!(!path.exists());
        assert_eq!(cache.get(k), Lookup::Miss);
    }

    #[test]
    fn wrong_key_header_is_rejected() {
        let dir = temp_dir("keyheader");
        let k = key(5);
        let mut cache = Cache::persistent(dir.0.clone()).unwrap();
        cache.put(k, &Value::Int(1)).unwrap();
        let path = dir.0.join(format!("{}.c", k.to_hex()));
        let mut bytes = fs::read(&path).unwrap();
        bytes[5] ^= 0x01;
        fs::write(&path, &bytes).unwrap();
        let mut cache = Cache::persistent(dir.0.clone()).unwrap();
        assert_eq!(cache.get(k), Lookup::Corrupt);
    }

    #[test]
    fn truncated_entry_is_rejected() {
        let dir = temp_dir("truncated");
        let k = key(6);
        let mut cache = Cache::persistent(dir.0.clone()).unwrap();
        cache.put(k, &Value::Str("hello".into())).unwrap();
        let path = dir.0.join(format!("{}.c", k.to_hex()));
        let bytes = fs::read(&path).unwrap();
        fs::write(&path, &bytes[..bytes.len() - 4]).unwrap();
        let mut cache = Cache::persistent(dir.0.clone()).unwrap();
        assert_eq!(cache.get(k), Lookup::Corrupt);
    }

    #[test]
    fn eviction_is_bounded_and_lru() {
        let mut cache = Cache::open(CacheConfig::memory().with_limits(2, 1 << 20)).unwrap();
        cache.put(key(10), &Value::Int(10)).unwrap();
        cache.put(key(11), &Value::Int(11)).unwrap();
        assert_eq!(cache.get(key(10)), Lookup::Hit(Value::Int(10)));
        cache.put(key(12), &Value::Int(12)).unwrap();
        assert_eq!(cache.stats().entries, 2);
        assert_eq!(cache.get(key(11)), Lookup::Miss);
        assert_eq!(cache.get(key(10)), Lookup::Hit(Value::Int(10)));
        assert_eq!(cache.get(key(12)), Lookup::Hit(Value::Int(12)));
        assert!(cache.stats().evictions >= 1);
    }

    #[test]
    fn persistent_eviction_removes_files() {
        let dir = temp_dir("evict");
        let mut cache =
            Cache::open(CacheConfig::persistent(dir.0.clone()).with_limits(2, 1 << 20)).unwrap();
        for n in 0..4 {
            cache.put(key(n), &Value::Int(n)).unwrap();
        }
        assert_eq!(cache.stats().entries, 2);
        let files = fs::read_dir(&dir.0)
            .unwrap()
            .filter_map(|entry| entry.ok())
            .filter(|entry| entry.path().extension().map(|e| e == "c").unwrap_or(false))
            .count();
        assert_eq!(files, 2);
    }

    #[test]
    fn verify_all_detects_corruption() {
        let dir = temp_dir("verify");
        let mut cache = Cache::persistent(dir.0.clone()).unwrap();
        let good = key(20);
        let bad = key(21);
        cache.put(good, &Value::Int(1)).unwrap();
        cache.put(bad, &Value::Int(2)).unwrap();
        let path = dir.0.join(format!("{}.c", bad.to_hex()));
        fs::write(&path, b"garbage").unwrap();
        let report = cache.verify_all();
        assert_eq!(report.checked, 2);
        assert_eq!(report.valid, 1);
        assert_eq!(report.corrupt, 1);
        assert_eq!(report.removed, 1);
        assert_eq!(cache.stats().entries, 1);
    }

    #[test]
    fn clear_removes_entries() {
        let dir = temp_dir("clear");
        let mut cache = Cache::persistent(dir.0.clone()).unwrap();
        cache.put(key(30), &Value::Int(1)).unwrap();
        cache.put(key(31), &Value::Int(2)).unwrap();
        assert_eq!(cache.clear(), 2);
        assert!(cache.entries().is_empty());
        assert_eq!(cache.get(key(30)), Lookup::Miss);
        let remaining = fs::read_dir(&dir.0).unwrap().count();
        assert!(remaining <= 1, "temp files may remain, entries must not");
    }

    #[test]
    fn oversized_value_is_not_stored() {
        let mut cache = Cache::new_small_for_test(64);
        let big = Value::Str("x".repeat(200));
        assert!(!cache.put(key(40), &big).unwrap());
        assert_eq!(cache.stats().entries, 0);
        assert_eq!(cache.stats().rejected, 1);
    }

    #[test]
    fn stale_temp_files_are_removed_on_open() {
        let dir = temp_dir("stale");
        fs::write(dir.0.join(".tmp-1-2-deadbeef"), b"junk").unwrap();
        let cache = Cache::persistent(dir.0.clone()).unwrap();
        assert_eq!(cache.stats().entries, 0);
        assert!(!dir.0.join(".tmp-1-2-deadbeef").exists());
    }

    #[test]
    fn same_value_different_recipe_does_not_hit() {
        let mut cache = Cache::memory().unwrap();
        let add = key_for_owned(Recipe::Add, &[Value::Int(1), Value::Int(2)]).unwrap();
        let mul = key_for_owned(Recipe::Mul, &[Value::Int(1), Value::Int(2)]).unwrap();
        cache.put(add, &Value::Int(3)).unwrap();
        assert_eq!(cache.get(mul), Lookup::Miss);
    }

    #[test]
    fn cache_key_rejects_huge_value() {
        let huge = Value::Str("x".repeat(MAX_CACHE_VALUE + 1));
        assert!(key_for_owned(Recipe::Len, &[huge]).is_err());
    }

    impl Cache {
        fn new_small_for_test(max_bytes: usize) -> Cache {
            Cache::open(CacheConfig::memory().with_limits(4, max_bytes)).unwrap()
        }
    }
}
