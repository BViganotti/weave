//! Honest, locally measured Weave benchmarks. No fabricated numbers and no
//! external benchmarking crate.

use std::hint::black_box;
use std::time::{Instant, SystemTime, UNIX_EPOCH};
use weave_cache::CacheConfig;
use weave_core::{Transaction, TxOp, Value};
use weave_sched::Engine;

#[derive(Clone, Debug)]
struct Timing {
    scenario: &'static str,
    nodes: usize,
    operations: usize,
    mean_us: f64,
    min_us: f64,
    max_us: f64,
    recomputed: usize,
}

fn summarize(
    scenario: &'static str,
    nodes: usize,
    _iterations: usize,
    samples: &[f64],
    recomputed: usize,
) -> Timing {
    let total: f64 = samples.iter().sum();
    Timing {
        scenario,
        nodes,
        operations: samples.len(),
        mean_us: total / samples.len() as f64,
        min_us: samples.iter().copied().fold(f64::INFINITY, f64::min),
        max_us: samples.iter().copied().fold(0.0, f64::max),
        recomputed,
    }
}

fn chain_commit(nodes: usize, iterations: usize) -> Timing {
    let (graph, input) = weave_bench::chain(nodes);
    let mut engine = Engine::from_graph(graph).unwrap();
    engine.rebuild().unwrap();
    let tx_a = Transaction::from_ops(vec![TxOp::set_value(input, Value::Int(10))]).unwrap();
    let tx_b = Transaction::from_ops(vec![TxOp::set_value(input, Value::Int(20))]).unwrap();
    for index in 0..3 {
        engine
            .commit(if index % 2 == 0 { &tx_a } else { &tx_b })
            .unwrap();
    }
    let mut samples = Vec::with_capacity(iterations);
    for index in 0..iterations {
        let start = Instant::now();
        let report = engine
            .commit(if index % 2 == 0 { &tx_a } else { &tx_b })
            .unwrap();
        black_box(report.changed_count());
        samples.push(start.elapsed().as_secs_f64() * 1_000_000.0);
    }
    let recomputed = engine.last_report().unwrap().recomputed.len();
    summarize(
        "chain edit (root)",
        engine.graph().len(),
        iterations,
        &samples,
        recomputed,
    )
}

fn star_commit(width: usize, iterations: usize) -> Timing {
    let (graph, input) = weave_bench::star(width);
    let mut engine = Engine::from_graph(graph).unwrap();
    engine.rebuild().unwrap();
    let tx_a = Transaction::from_ops(vec![TxOp::set_value(input, Value::Int(10))]).unwrap();
    let tx_b = Transaction::from_ops(vec![TxOp::set_value(input, Value::Int(20))]).unwrap();
    for index in 0..3 {
        engine
            .commit(if index % 2 == 0 { &tx_a } else { &tx_b })
            .unwrap();
    }
    let mut samples = Vec::with_capacity(iterations);
    for index in 0..iterations {
        let start = Instant::now();
        let report = engine
            .commit(if index % 2 == 0 { &tx_a } else { &tx_b })
            .unwrap();
        black_box(report.changed_count());
        samples.push(start.elapsed().as_secs_f64() * 1_000_000.0);
    }
    let recomputed = engine.last_report().unwrap().recomputed.len();
    summarize(
        "star edit (fan-out)",
        engine.graph().len(),
        iterations,
        &samples,
        recomputed,
    )
}

fn dynamic_commit(width: usize, iterations: usize) -> Timing {
    let (graph, input) = weave_bench::dynamic_layers(width);
    let mut engine = Engine::from_graph(graph).unwrap();
    engine.rebuild().unwrap();
    let tx_a = Transaction::from_ops(vec![TxOp::set_value(input, Value::Int(2))]).unwrap();
    let tx_b = Transaction::from_ops(vec![TxOp::set_value(input, Value::Int(3))]).unwrap();
    for index in 0..3 {
        engine
            .commit(if index % 2 == 0 { &tx_a } else { &tx_b })
            .unwrap();
    }
    let mut samples = Vec::with_capacity(iterations);
    for index in 0..iterations {
        let start = Instant::now();
        let report = engine
            .commit(if index % 2 == 0 { &tx_a } else { &tx_b })
            .unwrap();
        black_box(report.changed_count());
        samples.push(start.elapsed().as_secs_f64() * 1_000_000.0);
    }
    let recomputed = engine.last_report().unwrap().recomputed.len();
    summarize(
        "dynamic selects",
        engine.graph().len(),
        iterations,
        &samples,
        recomputed,
    )
}

fn full_rebuild(nodes: usize, iterations: usize) -> Timing {
    let (graph, _) = weave_bench::chain(nodes);
    let mut engine = Engine::from_graph(graph).unwrap();
    engine.rebuild().unwrap();
    let mut samples = Vec::with_capacity(iterations);
    for _ in 0..iterations {
        let start = Instant::now();
        let report = engine.rebuild().unwrap();
        black_box(report.recomputed.len());
        samples.push(start.elapsed().as_secs_f64() * 1_000_000.0);
    }
    let recomputed = engine.last_report().unwrap().recomputed.len();
    summarize(
        "full rebuild",
        engine.graph().len(),
        iterations,
        &samples,
        recomputed,
    )
}

fn cache_warm(width: usize, iterations: usize) -> Timing {
    let (graph, _) = weave_bench::star(width);
    let config = CacheConfig::memory().with_limits(2048, 64 << 20);
    let mut engine = Engine::from_graph_with_cache(graph, config).unwrap();
    engine.rebuild().unwrap();
    // Second rebuild is served by the cache; keep the engine warm.
    engine.rebuild().unwrap();
    let mut samples = Vec::with_capacity(iterations);
    for _ in 0..iterations {
        let start = Instant::now();
        let report = engine.rebuild().unwrap();
        black_box(report.cache_hits.len());
        samples.push(start.elapsed().as_secs_f64() * 1_000_000.0);
    }
    let report = engine.last_report().unwrap();
    assert_eq!(
        report.recomputed.len(),
        0,
        "warm cache must be fully served"
    );
    summarize(
        "cache-warm rebuild",
        engine.graph().len(),
        iterations,
        &samples,
        report.cache_hits.len(),
    )
}

fn row(timing: &Timing) -> String {
    format!(
        "| {:<22} | {:>5} | {:>5} | {:>10.1} | {:>10.1} | {:>10.1} | {:>5} |",
        timing.scenario,
        timing.nodes,
        timing.operations,
        timing.mean_us,
        timing.min_us,
        timing.max_us,
        timing.recomputed
    )
}

fn environment() -> String {
    let timestamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_secs())
        .unwrap_or(0);
    format!(
        "os={} arch={} profile={} epoch_seconds={timestamp} engine={}",
        std::env::consts::OS,
        std::env::consts::ARCH,
        if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        },
        env!("CARGO_PKG_VERSION")
    )
}

fn main() {
    let write = std::env::args().any(|arg| arg == "--write");
    println!("Weave benchmarks");
    println!("{}", environment());
    if cfg!(debug_assertions) {
        eprintln!("warning: this is a debug build; run with --release for comparable numbers");
    }
    println!();

    let mut results = Vec::new();
    results.push(chain_commit(64, 101));
    results.push(chain_commit(512, 101));
    results.push(chain_commit(2048, 31));
    results.push(star_commit(256, 51));
    results.push(dynamic_commit(64, 51));
    results.push(full_rebuild(512, 21));
    results.push(cache_warm(256, 51));

    println!(
        "| {:<22} | {:>5} | {:>5} | {:>10} | {:>10} | {:>10} | {:>5} |",
        "scenario", "nodes", "runs", "mean µs", "min µs", "max µs", "served"
    );
    println!(
        "|{:-<24}|{:-<7}|{:-<7}|{:-<12}|{:-<12}|{:-<12}|{:-<7}|",
        "", "", "", "", "", "", ""
    );
    for result in &results {
        println!("{}", row(result));
    }

    if write {
        let mut markdown = String::new();
        markdown.push_str("# Benchmark results\n\n");
        markdown.push_str(
            "Generated locally by `cargo run --release -p weave-bench -- --write`.\n\
             These are real measurements from the run recorded below, not targets or estimates.\n\
             Wall-clock numbers are for humans; deterministic trace hashes never include timing.\n\n",
        );
        markdown.push_str(&format!("```\n{}\n```\n\n", environment()));
        markdown.push_str("| scenario | nodes | runs | mean µs | min µs | max µs | served |\n");
        markdown.push_str("|---|---:|---:|---:|---:|---:|---:|\n");
        for result in &results {
            markdown.push_str(&format!(
                "| {} | {} | {} | {:.1} | {:.1} | {:.1} | {} |\n",
                result.scenario,
                result.nodes,
                result.operations,
                result.mean_us,
                result.min_us,
                result.max_us,
                result.recomputed
            ));
        }
        markdown.push_str(
            "\nReproduce on your machine with the same command. Compare only runs on the same\n\
             machine and profile. The benchmark crate is not part of the product binary.\n",
        );
        match std::fs::write("bench/RESULTS.md", markdown) {
            Ok(()) => println!("\nwrote bench/RESULTS.md"),
            Err(error) => eprintln!("\ncould not write bench/RESULTS.md: {error}"),
        }
    }
}
