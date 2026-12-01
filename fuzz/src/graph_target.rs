//! Graph and transaction fuzzing against a small live engine.

#![forbid(unsafe_code)]

use crate::rng::Rng;
use crate::FuzzStats;
use weave_core::{NodeRef, Recipe, Transaction, TxOp, Value};
use weave_sched::Engine;

fn random_value(rng: &mut Rng, depth: usize) -> Value {
    match rng.below(9) {
        0 => Value::Int(rng.next_u64() as i64),
        1 => Value::Float(f64::from_bits(rng.next_u64())),
        2 => Value::Bool(rng.percent(50)),
        3 => {
            let len = rng.below(256);
            let text: String = (0..len)
                .map(|_| {
                    let code = rng.below(0x2000) as u32;
                    char::from_u32(code).unwrap_or('x')
                })
                .collect();
            Value::Str(text)
        }
        4 => Value::Blob({
            let len = rng.below(64);
            rng.bytes(len)
        }),
        5 if depth < 34 => {
            let count = rng.below(5);
            let mut items = Vec::with_capacity(count);
            for _ in 0..count {
                items.push(random_value(rng, depth + 1));
            }
            Value::List(items)
        }
        6 => Value::Str("x".repeat(rng.below(2048))),
        7 => Value::List(vec![Value::Int(rng.below(100) as i64); rng.below(8)]),
        _ => Value::Int(0),
    }
}

fn random_label(rng: &mut Rng) -> String {
    match rng.below(5) {
        0 => format!("node-{}", rng.below(10000)),
        1 => String::new(),
        2 => "bad\nlabel".into(),
        3 => "x".repeat(rng.below(200)),
        _ => ["a", "b", "c", "d", "cond", "missing"]
            .get(rng.below(6))
            .unwrap_or(&"x")
            .to_string(),
    }
}

fn random_ref(rng: &mut Rng) -> NodeRef {
    if rng.percent(60) {
        NodeRef::Label(random_label(rng))
    } else {
        NodeRef::Id(weave_core::NodeId::from_raw(rng.below(6000) as u64))
    }
}

fn recipe(rng: &mut Rng) -> Recipe {
    match rng.below(10) {
        0 => Recipe::Const,
        1 => Recipe::Add,
        2 => Recipe::Sub,
        3 => Recipe::Mul,
        4 => Recipe::Sum,
        5 => Recipe::Select,
        6 => Recipe::List,
        7 => Recipe::Len,
        8 => Recipe::Index,
        _ => Recipe::Concat,
    }
}

fn transaction(rng: &mut Rng) -> weave_core::Result<Transaction> {
    let count = 1 + rng.below(4);
    let mut ops = Vec::with_capacity(count);
    for _ in 0..count {
        let op = match rng.below(6) {
            0 => TxOp::Add {
                label: random_label(rng),
                recipe: recipe(rng),
                inputs: (0..rng.below(8)).map(|_| random_ref(rng)).collect(),
            },
            1 => TxOp::SetValue {
                node: random_ref(rng),
                value: random_value(rng, 0),
            },
            2 => TxOp::SetInputs {
                node: random_ref(rng),
                inputs: (0..rng.below(130)).map(|_| random_ref(rng)).collect(),
            },
            3 => TxOp::SetRecipe {
                node: random_ref(rng),
                recipe: recipe(rng),
            },
            4 => TxOp::Rename {
                node: random_ref(rng),
                label: random_label(rng),
            },
            _ => TxOp::Remove {
                node: random_ref(rng),
            },
        };
        ops.push(op);
    }
    Transaction::from_ops(ops)
}

fn base() -> Engine {
    let mut engine = Engine::new();
    let tx = Transaction::from_ops(vec![
        TxOp::add("a", Recipe::Const, vec![]),
        TxOp::set_value("a", Value::Int(2)),
        TxOp::add("b", Recipe::Const, vec![]),
        TxOp::set_value("b", Value::Int(3)),
        TxOp::add("cond", Recipe::Const, vec![]),
        TxOp::set_value("cond", Value::Bool(true)),
        TxOp::add(
            "c",
            Recipe::Add,
            vec![NodeRef::label("a"), NodeRef::label("b")],
        ),
        TxOp::add(
            "d",
            Recipe::Select,
            vec![
                NodeRef::label("cond"),
                NodeRef::label("c"),
                NodeRef::label("a"),
            ],
        ),
    ])
    .expect("base transaction");
    engine.commit(&tx).expect("base commit");
    engine
}

/// Run the graph target.
pub fn run(iterations: u64, seed: u64) -> FuzzStats {
    let mut rng = Rng::new(seed ^ 0x4752_4150_485f_5f31);
    let mut stats = FuzzStats::default();
    let mut engine = base();
    let mut generation = engine.generation();
    for case in 0..iterations {
        let case_seed = seed.wrapping_add(case);
        if engine.graph().len() > 128 || case % 96 == 0 {
            engine = base();
            generation = engine.generation();
        }
        stats.cases += 1;
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let tx = match transaction(&mut rng) {
                Ok(tx) => tx,
                Err(_) => return Ok::<bool, String>(false),
            };
            match engine.commit(&tx) {
                Ok(_) => {
                    engine
                        .graph()
                        .check_invariants()
                        .map_err(|error| error.to_string())?;
                    generation = engine.generation();
                    Ok(true)
                }
                Err(_) => {
                    if engine.generation() != generation {
                        return Err("failed commit advanced the generation".into());
                    }
                    engine
                        .graph()
                        .check_invariants()
                        .map_err(|error| error.to_string())?;
                    Ok(false)
                }
            }
        }));
        match result {
            Ok(Ok(true)) => stats.accepted += 1,
            Ok(Ok(false)) => stats.rejected += 1,
            Ok(Err(message)) => {
                stats.panics += 1;
                eprintln!("graph failure seed={case_seed}: {message}");
                engine = base();
                generation = engine.generation();
            }
            Err(_) => {
                stats.panics += 1;
                eprintln!("graph panicked at seed={case_seed}");
                engine = base();
                generation = engine.generation();
            }
        }
        stats.checks += 1;
    }
    stats
}
