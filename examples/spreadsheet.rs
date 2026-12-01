//! A tiny live spreadsheet: edit one cell, recompute only its dependents.
//!
//! Run with: cargo run -p weave-examples --example spreadsheet

use weave_core::{NodeRef, Recipe, Transaction, TxOp, Value};
use weave_sched::Engine;

fn main() {
    let mut engine = Engine::new();
    let tx = Transaction::from_ops(vec![
        TxOp::add("A1", Recipe::Const, vec![]),
        TxOp::set_value("A1", Value::Int(12)),
        TxOp::add("A2", Recipe::Const, vec![]),
        TxOp::set_value("A2", Value::Int(7)),
        TxOp::add("B1", Recipe::Const, vec![]),
        TxOp::set_value("B1", Value::Int(4)),
        TxOp::add("B2", Recipe::Const, vec![]),
        TxOp::set_value("B2", Value::Int(6)),
        TxOp::add(
            "Row1",
            Recipe::Add,
            vec![NodeRef::label("A1"), NodeRef::label("B1")],
        ),
        TxOp::add(
            "Row2",
            Recipe::Add,
            vec![NodeRef::label("A2"), NodeRef::label("B2")],
        ),
        TxOp::add(
            "Total",
            Recipe::Sum,
            vec![NodeRef::label("Row1"), NodeRef::label("Row2")],
        ),
        TxOp::add(
            "Tax",
            Recipe::Mul,
            vec![NodeRef::label("Total"), NodeRef::label("A2")],
        ),
    ])
    .unwrap();
    let report = engine.commit(&tx).unwrap();
    println!(
        "initial commit: {} nodes, {} values changed, trace {}",
        engine.graph().len(),
        report.changed_count(),
        report.trace.short()
    );

    for node in engine.graph().iter() {
        println!(
            "  {:<8} {:<5} {}",
            node.label(),
            node.recipe().name(),
            display(node)
        );
    }

    let before = engine.stats();
    let tx = Transaction::from_ops(vec![TxOp::set_value("A1", Value::Int(20))]).unwrap();
    let report = engine.commit(&tx).unwrap();
    println!("\nedit A1 -> 20");
    println!(
        "  affected   {:?}",
        report
            .dirty
            .iter()
            .map(|id| engine.graph().get(*id).unwrap().label())
            .collect::<Vec<_>>()
    );
    println!(
        "  recomputed {:?}",
        report
            .recomputed
            .iter()
            .map(|id| engine.graph().get(*id).unwrap().label())
            .collect::<Vec<_>>()
    );
    println!("  value changes {}", report.changes.len());
    println!(
        "  evaluations {}",
        engine.stats().node_evaluations - before.node_evaluations
    );
    println!(
        "  Row2 untouched: {}",
        engine.graph().get_by_label("Row2").unwrap().value() == Some(&Value::Int(13))
    );
    println!(
        "  Total now: {}",
        display(engine.graph().get_by_label("Total").unwrap())
    );
}

fn display(node: &weave_core::Node) -> String {
    match node.value() {
        Some(value) => format!("{value}"),
        None => "<unset>".into(),
    }
}
