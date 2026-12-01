//! Weave's deterministic fuzzer.
//!
//! ```sh
//! cargo run --release -p weave-fuzz
//! cargo run --release -p weave-fuzz -- --iterations 100000 --seed 7
//! cargo run --release -p weave-fuzz -- --target json
//! ```

use std::env;
use std::process::ExitCode;
use weave_fuzz::codec_target;
use weave_fuzz::graph_target;
use weave_fuzz::json_target;
use weave_fuzz::FuzzStats;

fn usage() {
    eprintln!("usage: weave-fuzz [--iterations N] [--seed N] [--target all|json|codec|graph]");
}

fn parse_u64(flag: &str, value: Option<&String>) -> Result<u64, String> {
    let text = value.ok_or_else(|| format!("{flag} needs a value"))?;
    text.parse::<u64>()
        .map_err(|_| format!("{flag} must be an unsigned integer, got {text:?}"))
}

fn main() -> ExitCode {
    std::panic::set_hook(Box::new(|_| {
        // Caught panics are reported with their seed by each target. Keeping the
        // hook quiet makes the fuzz output readable; an uncaught panic still
        // aborts the process with a non-zero code.
    }));
    let mut iterations = 20_000u64;
    let mut seed = 0x5eed_1234_abcd_9876u64;
    let mut target = "all".to_string();
    let args: Vec<String> = env::args().skip(1).collect();
    let mut index = 0;
    while index < args.len() {
        match args[index].as_str() {
            "--iterations" => {
                match parse_u64("--iterations", args.get(index + 1)) {
                    Ok(value) => iterations = value,
                    Err(message) => {
                        eprintln!("{message}");
                        usage();
                        return ExitCode::from(2);
                    }
                }
                index += 2;
            }
            "--seed" => {
                match parse_u64("--seed", args.get(index + 1)) {
                    Ok(value) => seed = value,
                    Err(message) => {
                        eprintln!("{message}");
                        usage();
                        return ExitCode::from(2);
                    }
                }
                index += 2;
            }
            "--target" => {
                match args.get(index + 1) {
                    Some(value) => target = value.clone(),
                    None => {
                        usage();
                        return ExitCode::from(2);
                    }
                }
                index += 2;
            }
            "--help" | "-h" => {
                usage();
                return ExitCode::SUCCESS;
            }
            other => {
                eprintln!("unknown argument {other:?}");
                usage();
                return ExitCode::from(2);
            }
        }
    }
    if iterations == 0 || iterations > 10_000_000 {
        eprintln!("iterations must be between 1 and 10,000,000");
        return ExitCode::from(2);
    }

    let mut total = FuzzStats::default();
    let mut failed = false;
    let mut run = |name: &str, stats: FuzzStats| {
        total.merge(stats);
        if stats.panics > 0 {
            failed = true;
        }
        println!(
            "{name:<6} cases={:<7} accepted={:<7} rejected={:<7} checks={:<7} panics={}",
            stats.cases, stats.accepted, stats.rejected, stats.checks, stats.panics
        );
    };
    match target.as_str() {
        "json" => run("json", json_target::run(iterations, seed)),
        "codec" => run("codec", codec_target::run(iterations, seed)),
        "graph" => run("graph", graph_target::run(iterations, seed)),
        "all" => {
            run("json", json_target::run(iterations, seed ^ 0x11));
            run("codec", codec_target::run(iterations, seed ^ 0x22));
            run("graph", graph_target::run(iterations, seed ^ 0x33));
        }
        other => {
            eprintln!("unknown target {other:?}");
            usage();
            return ExitCode::from(2);
        }
    }
    println!(
        "total  cases={} accepted={} rejected={} checks={} panics={} seed={seed:#x}",
        total.cases, total.accepted, total.rejected, total.checks, total.panics
    );
    if failed {
        eprintln!("fuzz failures detected");
        ExitCode::from(1)
    } else {
        ExitCode::SUCCESS
    }
}
