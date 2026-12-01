//! Persistent content-addressed cache across two engine sessions.
//!
//! Run with: cargo run -p weave-examples --example cache

use std::fs;
use weave_cache::CacheConfig;
use weave_core::{NodeRef, Recipe, Transaction, TxOp, Value};
use weave_examples::unique_temp_dir;
use weave_sched::Engine;

fn main() {
    let dir = unique_temp_dir("cache");
    println!("cache directory: {}", dir.display());
    let config = CacheConfig::persistent(&dir).with_limits(64, 4 << 20);

    let final_graph = {
        let mut engine = Engine::from_graph_with_cache(Default::default(), config.clone()).unwrap();
        let tx = Transaction::from_ops(vec![
            TxOp::add("base", Recipe::Const, vec![]),
            TxOp::set_value("base", Value::Int(6)),
            TxOp::add("twice", Recipe::Add, vec![NodeRef::label("base")]),
            TxOp::add(
                "result",
                Recipe::Mul,
                vec![NodeRef::label("twice"), NodeRef::label("base")],
            ),
        ])
        .unwrap();
        let report = engine.commit(&tx).unwrap();
        println!(
            "first run: recomputed {}, cache puts {}",
            report.recomputed.len(),
            engine.cache_stats().unwrap().puts
        );
        println!(
            "result = {}",
            engine
                .graph()
                .get_by_label("result")
                .unwrap()
                .value()
                .unwrap()
        );
        engine.graph().clone()
    };

    let mut engine = Engine::from_graph_with_cache(final_graph, config).unwrap();
    let report = engine.rebuild().unwrap();
    println!(
        "second run: recomputed {}, cache hits {}",
        report.recomputed.len(),
        report.cache_hits.len()
    );
    let stats = engine.cache_stats().unwrap();
    println!(
        "cache stats: {} entries, {} hits, {} corrupt",
        stats.entries, stats.hits, stats.corrupt
    );
    drop(engine);
    let _ = fs::remove_dir_all(&dir);
}
