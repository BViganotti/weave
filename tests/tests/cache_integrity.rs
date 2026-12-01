//! Acceptance: persistent cache survives restart, rejects corruption, bounds
//! its size and never changes the answer.

use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};
use weave_cache::CacheConfig;
use weave_core::{Graph, NodeRef, NodeSpec, Recipe, Transaction, TxOp, Value};
use weave_sched::Engine;
use weave_studio::demo;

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
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!(
        "weave-accept-cache-{tag}-{}-{stamp}-{nonce}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).unwrap();
    TempDir(path)
}

fn computed_count(graph: &Graph) -> usize {
    graph
        .iter()
        .filter(|node| !node.recipe().is_input())
        .count()
}

fn cache_files(dir: &PathBuf) -> Vec<PathBuf> {
    fs::read_dir(dir)
        .unwrap()
        .filter_map(|entry| entry.ok())
        .map(|entry| entry.path())
        .filter(|path| path.extension().map(|ext| ext == "c").unwrap_or(false))
        .collect()
}

#[test]
fn persistent_cache_survives_engine_restart() {
    let dir = temp_dir("restart");
    let (graph, _) = demo::build("spreadsheet").unwrap();
    let config = CacheConfig::persistent(dir.0.clone()).with_limits(256, 8 << 20);
    let computed = computed_count(&graph);

    let final_graph = {
        let mut engine = Engine::from_graph_with_cache(graph, config.clone()).unwrap();
        let report = engine.rebuild().unwrap();
        assert_eq!(report.recomputed.len(), computed);
        assert!(report.cache_hits.is_empty());
        assert!(engine.cache_stats().unwrap().puts >= computed as u64);
        engine.graph().clone()
    };
    assert_eq!(cache_files(&dir.0).len(), computed);

    let mut engine = Engine::from_graph_with_cache(final_graph.clone(), config).unwrap();
    let report = engine.rebuild().unwrap();
    assert_eq!(report.recomputed.len(), 0, "all computed nodes should hit");
    assert_eq!(report.cache_hits.len(), computed);
    assert!(
        report.changes.is_empty(),
        "cache must return identical values"
    );
    assert_eq!(engine.cache_stats().unwrap().entries, computed);
    for node in final_graph.iter() {
        assert_eq!(
            engine.graph().get(node.id()).unwrap().value(),
            node.value(),
            "{}",
            node.label()
        );
    }
}

#[test]
fn corrupt_entries_are_rejected_and_recomputed() {
    let dir = temp_dir("corrupt");
    let (graph, _) = demo::build("spreadsheet").unwrap();
    let config = CacheConfig::persistent(dir.0.clone()).with_limits(256, 8 << 20);
    let computed = computed_count(&graph);

    let final_graph = {
        let mut engine = Engine::from_graph_with_cache(graph, config.clone()).unwrap();
        engine.rebuild().unwrap();
        engine.graph().clone()
    };
    let files = cache_files(&dir.0);
    assert_eq!(files.len(), computed);
    for file in &files {
        let mut bytes = fs::read(file).unwrap();
        let last = bytes.len() - 1;
        bytes[last] ^= 0xff;
        fs::write(file, bytes).unwrap();
    }

    let mut engine = Engine::from_graph_with_cache(final_graph.clone(), config.clone()).unwrap();
    let report = engine.rebuild().unwrap();
    assert_eq!(report.recomputed.len(), computed);
    assert!(
        report.cache_hits.is_empty(),
        "corrupt entries must never hit"
    );
    assert!(engine.cache_stats().unwrap().corrupt >= computed as u64);
    assert!(report.changes.is_empty(), "values must still be correct");

    let mut reference = Engine::from_graph(final_graph).unwrap();
    let reference_report = reference.rebuild().unwrap();
    assert!(reference_report.changes.is_empty());
    for node in reference.graph().iter() {
        assert_eq!(engine.graph().get(node.id()).unwrap().value(), node.value());
    }

    // Repaired entries are persisted again and can be verified.
    let verify = engine.verify_cache().unwrap();
    assert_eq!(verify.corrupt, 0);
    assert_eq!(verify.checked, computed);
}

#[test]
fn cache_eviction_is_bounded_and_values_remain_correct() {
    let dir = temp_dir("evict");
    let mut graph = Graph::new();
    let a = graph
        .add(NodeSpec::new("a", Recipe::Const, vec![]).unwrap())
        .unwrap();
    let b = graph
        .add(NodeSpec::new("b", Recipe::Const, vec![]).unwrap())
        .unwrap();
    graph.set_value(a, Value::Int(1)).unwrap();
    graph.set_value(b, Value::Int(2)).unwrap();
    let mut constants = Vec::new();
    for index in 0..12 {
        let constant = graph
            .add(NodeSpec::new(format!("k{index}"), Recipe::Const, vec![]).unwrap())
            .unwrap();
        graph
            .set_value(constant, Value::Int(index as i64 + 1))
            .unwrap();
        constants.push(constant);
    }
    for (index, constant) in constants.iter().enumerate() {
        graph
            .add(NodeSpec::new(format!("c{index}"), Recipe::Add, vec![a, *constant]).unwrap())
            .unwrap();
    }
    let config = CacheConfig::persistent(dir.0.clone()).with_limits(2, 1 << 20);
    let mut engine = Engine::from_graph_with_cache(graph, config).unwrap();
    engine.rebuild().unwrap();
    assert_eq!(engine.cache_stats().unwrap().entries, 2);
    assert!(engine.cache_stats().unwrap().evictions >= 10);
    assert!(cache_files(&dir.0).len() <= 2);

    let tx =
        Transaction::from_ops(vec![TxOp::set_value(NodeRef::label("a"), Value::Int(20))]).unwrap();
    engine.commit(&tx).unwrap();
    assert!(engine.cache_stats().unwrap().entries <= 2);
    assert!(cache_files(&dir.0).len() <= 2);

    let mut reference = Engine::from_graph(engine.graph().clone()).unwrap();
    reference.rebuild().unwrap();
    for index in 0..12 {
        let expected = Value::Int(20 + index as i64 + 1);
        assert_eq!(
            engine
                .graph()
                .get_by_label(&format!("c{index}"))
                .unwrap()
                .value(),
            Some(&expected)
        );
        assert_eq!(
            reference
                .graph()
                .get_by_label(&format!("c{index}"))
                .unwrap()
                .value(),
            Some(&expected)
        );
    }
    assert!(engine.clear_cache().unwrap() >= 1);
    assert_eq!(engine.cache_stats().unwrap().entries, 0);
}

#[test]
fn content_keys_are_shared_across_graphs() {
    let dir = temp_dir("shared");
    let config = CacheConfig::persistent(dir.0.clone()).with_limits(32, 1 << 20);

    let mut first = Graph::new();
    let a = first
        .add(NodeSpec::new("left", Recipe::Const, vec![]).unwrap())
        .unwrap();
    let b = first
        .add(NodeSpec::new("right", Recipe::Const, vec![]).unwrap())
        .unwrap();
    first.set_value(a, Value::Int(10)).unwrap();
    first.set_value(b, Value::Int(3)).unwrap();
    let first_c = first
        .add(NodeSpec::new("sum", Recipe::Add, vec![a, b]).unwrap())
        .unwrap();
    let mut engine = Engine::from_graph_with_cache(first, config.clone()).unwrap();
    engine.rebuild().unwrap();
    assert_eq!(
        engine.graph().get(first_c).unwrap().value(),
        Some(&Value::Int(13))
    );

    // Same recipe and values, different labels and ids.
    let mut second = Graph::new();
    let x = second
        .add(NodeSpec::new("x", Recipe::Const, vec![]).unwrap())
        .unwrap();
    let y = second
        .add(NodeSpec::new("y", Recipe::Const, vec![]).unwrap())
        .unwrap();
    second.set_value(x, Value::Int(10)).unwrap();
    second.set_value(y, Value::Int(3)).unwrap();
    let z = second
        .add(NodeSpec::new("z", Recipe::Add, vec![x, y]).unwrap())
        .unwrap();
    let mut other = Engine::from_graph_with_cache(second, config).unwrap();
    let report = other.rebuild().unwrap();
    assert_eq!(report.cache_hits, vec![z]);
    assert_eq!(other.graph().get(z).unwrap().value(), Some(&Value::Int(13)));
}

#[test]
fn partial_corruption_serves_only_verified_entries() {
    let dir = temp_dir("partial");
    let mut graph = Graph::new();
    let a = graph
        .add(NodeSpec::new("a", Recipe::Const, vec![]).unwrap())
        .unwrap();
    graph.set_value(a, Value::Int(4)).unwrap();
    let b = graph
        .add(NodeSpec::new("b", Recipe::Mul, vec![a]).unwrap())
        .unwrap();
    let c = graph
        .add(NodeSpec::new("c", Recipe::Abs, vec![b]).unwrap())
        .unwrap();
    let config = CacheConfig::persistent(dir.0.clone()).with_limits(16, 1 << 20);
    {
        let mut engine = Engine::from_graph_with_cache(graph.clone(), config.clone()).unwrap();
        engine.rebuild().unwrap();
    }
    let files = cache_files(&dir.0);
    assert_eq!(files.len(), 2);
    // Corrupt exactly one entry.
    let mut bytes = fs::read(&files[0]).unwrap();
    let last = bytes.len() - 1;
    bytes[last] ^= 0x01;
    fs::write(&files[0], bytes).unwrap();

    let mut engine = Engine::from_graph_with_cache(graph, config).unwrap();
    let report = engine.rebuild().unwrap();
    assert_eq!(report.recomputed.len(), 1);
    assert_eq!(report.cache_hits.len(), 1);
    assert_eq!(engine.graph().get(c).unwrap().value(), Some(&Value::Int(4)));
}
