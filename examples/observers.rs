//! Incremental queries and observers.
//!
//! Run with: cargo run -p weave-examples --example observers

use std::collections::BTreeSet;
use weave_core::{NodeRef, Recipe, Transaction, TxOp, Value};
use weave_query::{ObserverHub, QueryKind, QuerySet};
use weave_sched::Engine;

fn main() {
    let mut engine = Engine::new();
    let tx = Transaction::from_ops(vec![
        TxOp::add("a", Recipe::Const, vec![]),
        TxOp::set_value("a", Value::Int(2)),
        TxOp::add("b", Recipe::Const, vec![]),
        TxOp::set_value("b", Value::Int(3)),
        TxOp::add(
            "sum",
            Recipe::Add,
            vec![NodeRef::label("a"), NodeRef::label("b")],
        ),
    ])
    .unwrap();
    let report = engine.commit(&tx).unwrap();
    let sum = engine.graph().get_by_label("sum").unwrap().id();

    let b = engine.graph().get_by_label("b").unwrap().id();
    let mut queries = QuerySet::new();
    queries
        .add("sum", QueryKind::Sum, vec![sum], engine.graph(), report.seq)
        .unwrap();
    queries
        .add("b", QueryKind::Sum, vec![b], engine.graph(), report.seq)
        .unwrap();
    let mut hub = ObserverHub::new();
    let watcher = hub.subscribe(Some(vec![sum])).unwrap();

    let tx = Transaction::from_ops(vec![TxOp::set_value("a", Value::Int(40))]).unwrap();
    let report = engine.commit(&tx).unwrap();
    hub.notify(&report);
    let events = hub.drain(watcher, 16).unwrap();
    println!("observer events: {}", events.len());
    for event in events {
        println!("  {} {:?} -> {:?}", event.label, event.old, event.new);
    }

    let changed: BTreeSet<_> = report.changes.iter().map(|change| change.node).collect();
    let updates = queries.refresh(&changed, engine.graph(), report.seq);
    for update in updates {
        println!(
            "query {} = {:?} ({} recomputations)",
            update.name, update.value, update.recomputations
        );
    }
    let unrelated = queries
        .list()
        .into_iter()
        .find(|query| query.name() == "b")
        .unwrap();
    println!(
        "unrelated query recomputations: {}",
        unrelated.recomputations()
    );
}
