//! Atomic transactions: a failed edit leaves no trace.
//!
//! Run with: cargo run -p weave-examples --example rollback

use weave_core::{NodeRef, Recipe, Transaction, TxOp, Value};
use weave_sched::Engine;

fn main() {
    let mut engine = Engine::new();
    let tx = Transaction::from_ops(vec![
        TxOp::add("a", Recipe::Const, vec![]),
        TxOp::set_value("a", Value::Int(3)),
        TxOp::add("b", Recipe::Mul, vec![NodeRef::label("a")]),
    ])
    .unwrap();
    engine.commit(&tx).unwrap();
    let before = engine.graph().clone();

    // Feeding a string to a multiplication makes evaluation fail.
    let bad = Transaction::from_ops(vec![TxOp::set_value("a", Value::Str("nope".into()))]).unwrap();
    match engine.commit(&bad) {
        Ok(report) => println!("unexpected success: {report:?}"),
        Err(error) => {
            println!("rejected: {error}");
            println!("generation unchanged: {}", engine.generation() == 1);
            println!(
                "a restored: {:?}",
                engine.graph().get_by_label("a").unwrap().value()
            );
            println!("failures counted: {}", engine.stats().failures);
        }
    }

    // A cycle is rejected before evaluation.
    let cycle = Transaction::from_ops(vec![
        TxOp::SetRecipe {
            node: NodeRef::label("a"),
            recipe: Recipe::List,
        },
        TxOp::SetInputs {
            node: NodeRef::label("a"),
            inputs: vec![NodeRef::label("b")],
        },
    ])
    .unwrap();
    match engine.commit(&cycle) {
        Ok(_) => println!("unexpected cycle success"),
        Err(error) => println!(
            "cycle rejected: {} ({})",
            error.kind().as_str(),
            error.message()
        ),
    }
    println!("still identical: {}", engine.graph().len() == before.len());
}
