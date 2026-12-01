//! Public API integration tests for weave-cache.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use weave_cache::{key_for_owned, Cache, CacheConfig, Lookup};
use weave_core::{Recipe, Value};

static COUNTER: AtomicU64 = AtomicU64::new(0);

struct TempDir(PathBuf);
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn temp_dir() -> TempDir {
    let nonce = COUNTER.fetch_add(1, Ordering::Relaxed);
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!(
        "weave-public-cache-{}-{stamp}-{nonce}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    TempDir(path)
}

#[test]
fn memory_cache_public_flow() {
    let mut cache = Cache::memory().unwrap();
    let key = key_for_owned(Recipe::Add, &[Value::Int(1), Value::Int(2)]).unwrap();
    assert_eq!(cache.get(key), Lookup::Miss);
    assert!(cache.put(key, &Value::Int(3)).unwrap());
    assert_eq!(cache.get(key), Lookup::Hit(Value::Int(3)));
    assert_eq!(cache.stats().hits, 1);
    assert_eq!(cache.entries().len(), 1);
    assert_eq!(cache.clear(), 1);
    assert_eq!(cache.get(key), Lookup::Miss);
}

#[test]
fn persistent_cache_and_integrity_scan() {
    let dir = temp_dir();
    let config = CacheConfig::persistent(dir.0.clone()).with_limits(8, 1 << 20);
    let key = key_for_owned(Recipe::Len, &[Value::Str("hello".into())]).unwrap();
    {
        let mut cache = Cache::open(config.clone()).unwrap();
        cache.put(key, &Value::Int(5)).unwrap();
        assert!(cache.is_persistent());
    }
    let mut cache = Cache::open(config).unwrap();
    assert_eq!(cache.get(key), Lookup::Hit(Value::Int(5)));
    let report = cache.verify_all();
    assert_eq!(report.checked, 1);
    assert_eq!(report.valid, 1);
    assert_eq!(report.corrupt, 0);

    let path = dir.0.join(format!("{}.c", key.to_hex()));
    let mut bytes = fs::read(&path).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0xff;
    fs::write(&path, bytes).unwrap();
    assert_eq!(cache.get(key), Lookup::Corrupt);
    assert_eq!(cache.get(key), Lookup::Miss);
    assert!(cache.stats().corrupt >= 1);
}

#[test]
fn eviction_and_oversized_values_are_bounded() {
    let mut cache = Cache::open(CacheConfig::memory().with_limits(2, 128)).unwrap();
    for index in 0..4 {
        let key = key_for_owned(Recipe::Add, &[Value::Int(index)]).unwrap();
        let stored = cache.put(key, &Value::Int(index)).unwrap();
        assert!(stored);
    }
    assert!(cache.stats().entries <= 2);
    assert!(cache.stats().evictions >= 2);

    let key = key_for_owned(Recipe::Len, &[Value::Int(0)]).unwrap();
    assert!(!cache.put(key, &Value::Str("x".repeat(1000))).unwrap());
    assert!(cache.stats().rejected >= 1);
}
