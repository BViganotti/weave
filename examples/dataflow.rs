//! Dynamic dependencies: only the selected branch is observed.
//!
//! Run with: cargo run -p weave-examples --example dataflow

use weave_core::{NodeRef, Recipe, Transaction, TxOp, Value};
use weave_sched::Engine;

fn main() {
    let mut engine = Engine::new();
    let tx = Transaction::from_ops(vec![
        TxOp::add("cond", Recipe::Const, vec![]),
        TxOp::set_value("cond", Value::Bool(true)),
        TxOp::add("left", Recipe::Const, vec![]),
        TxOp::set_value("left", Value::Int(10)),
        TxOp::add("right", Recipe::Const, vec![]),
        TxOp::set_value("right", Value::Int(20)),
        TxOp::add(
            "pick",
            Recipe::Select,
            vec![
                NodeRef::label("cond"),
                NodeRef::label("left"),
                NodeRef::label("right"),
            ],
        ),
        TxOp::add(
            "label",
            Recipe::Select,
            vec![
                NodeRef::label("cond"),
                NodeRef::label("left"),
                NodeRef::label("right"),
            ],
        ),
    ])
    .unwrap();
    engine.commit(&tx).unwrap();
    let pick = engine.graph().get_by_label("pick").unwrap().clone();
    println!(
        "pick = {:?}, observed deps = {:?}",
        pick.value(),
        pick.deps()
    );

    let tx = Transaction::from_ops(vec![TxOp::set_value("right", Value::Int(99))]).unwrap();
    let report = engine.commit(&tx).unwrap();
    println!(
        "changed unread branch: dirty nodes = {}",
        report.dirty.len()
    );
    println!(
        "pick still = {:?}",
        engine.graph().get_by_label("pick").unwrap().value()
    );

    let tx = Transaction::from_ops(vec![TxOp::set_value("cond", Value::Bool(false))]).unwrap();
    let report = engine.commit(&tx).unwrap();
    println!(
        "flipped condition: pick dirty = {}",
        report.dirty.iter().any(|id| *id == pick.id())
    );
    println!(
        "pick now = {:?}",
        engine.graph().get_by_label("pick").unwrap().value()
    );
    println!(
        "pick deps now = {:?}",
        engine.graph().get_by_label("pick").unwrap().deps()
    );
}
