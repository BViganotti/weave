//! Public API integration tests for weave-query.

use std::collections::BTreeSet;
use weave_core::{NodeRef, Recipe, Transaction, TxOp, Value};
use weave_query::{ObserverHub, QueryKind, QuerySet};
use weave_sched::Engine;

fn engine() -> Engine {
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
    engine.commit(&tx).unwrap();
    engine
}

#[test]
fn all_query_kinds_over_public_engine() {
    let engine = engine();
    let a = engine.graph().get_by_label("a").unwrap().id();
    let b = engine.graph().get_by_label("b").unwrap().id();
    let mut set = QuerySet::new();
    for (name, kind, expected) in [
        ("sum", QueryKind::Sum, Value::Int(5)),
        ("count", QueryKind::Count, Value::Int(2)),
        ("min", QueryKind::Min, Value::Int(2)),
        ("max", QueryKind::Max, Value::Int(3)),
        ("any", QueryKind::Any, Value::Bool(true)),
        ("all", QueryKind::All, Value::Bool(true)),
    ] {
        let id = set
            .add(name, kind, vec![a, b], engine.graph(), engine.generation())
            .unwrap();
        assert_eq!(set.get(id).unwrap().value(), Some(&expected), "{name}");
    }
    let list = set
        .add("list", QueryKind::Collect, vec![a, b], engine.graph(), 1)
        .unwrap();
    assert_eq!(
        set.get(list).unwrap().value(),
        Some(&Value::List(vec![Value::Int(2), Value::Int(3)]))
    );
}

#[test]
fn refresh_is_change_gated_and_observers_are_bounded() {
    let mut engine = engine();
    let a = engine.graph().get_by_label("a").unwrap().id();
    let b = engine.graph().get_by_label("b").unwrap().id();
    let mut set = QuerySet::new();
    let sum = set
        .add("a sum", QueryKind::Sum, vec![a], engine.graph(), 1)
        .unwrap();
    let untouched = set
        .add("b sum", QueryKind::Sum, vec![b], engine.graph(), 1)
        .unwrap();
    let mut hub = ObserverHub::new().with_limits(4, 2);
    let watcher = hub.subscribe(Some(vec![a])).unwrap();

    for value in 10..14 {
        let tx = Transaction::from_ops(vec![TxOp::set_value(a, Value::Int(value))]).unwrap();
        let report = engine.commit(&tx).unwrap();
        hub.notify(&report);
        let changed: BTreeSet<_> = report.changes.iter().map(|change| change.node).collect();
        set.refresh(&changed, engine.graph(), report.seq);
    }
    assert_eq!(set.get(sum).unwrap().value(), Some(&Value::Int(13)));
    assert_eq!(set.get(untouched).unwrap().recomputations(), 1);
    let stats = hub.stats(watcher).unwrap();
    assert_eq!(stats.queued, 2);
    assert!(stats.dropped > 0);
    assert_eq!(stats.watching, 1);
    let events = hub.drain(watcher, 8).unwrap();
    assert_eq!(events.len(), 2);
    assert!(hub.drain(watcher, 8).unwrap().is_empty());
    hub.unsubscribe(watcher).unwrap();
}

#[test]
fn query_errors_clear_values_and_limits_are_enforced() {
    let mut engine = Engine::new();
    let setup = Transaction::from_ops(vec![
        TxOp::add("a", Recipe::Const, vec![]),
        TxOp::set_value("a", Value::Int(2)),
        TxOp::add("b", Recipe::Const, vec![]),
        TxOp::set_value("b", Value::Int(3)),
    ])
    .unwrap();
    engine.commit(&setup).unwrap();
    let a = engine.graph().get_by_label("a").unwrap().id();
    let b = engine.graph().get_by_label("b").unwrap().id();
    let mut set = QuerySet::new().with_limit(2);
    set.add("one", QueryKind::Sum, vec![a], engine.graph(), 1)
        .unwrap();
    set.add("two", QueryKind::Sum, vec![b], engine.graph(), 1)
        .unwrap();
    assert!(set
        .add("three", QueryKind::Sum, vec![a], engine.graph(), 1)
        .is_err());

    let tx = Transaction::from_ops(vec![TxOp::set_value(a, Value::Str("x".into()))]).unwrap();
    let report = engine.commit(&tx).unwrap();
    let updates = set.refresh(&BTreeSet::from([a]), engine.graph(), report.seq);
    assert_eq!(updates.len(), 1);
    assert!(updates[0].error.is_some());
    assert_eq!(updates[0].value, None);
}
