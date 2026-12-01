//! Public API integration tests for weave-sched.

use weave_cache::CacheConfig;
use weave_core::{ErrorKind, NodeRef, Recipe, Transaction, TxOp, Value};
use weave_sched::Engine;

fn chain() -> Engine {
    let mut engine = Engine::new();
    let tx = Transaction::from_ops(vec![
        TxOp::add("a", Recipe::Const, vec![]),
        TxOp::set_value("a", Value::Int(2)),
        TxOp::add("b", Recipe::Mul, vec![NodeRef::label("a")]),
        TxOp::add("c", Recipe::Add, vec![NodeRef::label("b")]),
    ])
    .unwrap();
    engine.commit(&tx).unwrap();
    engine
}

#[test]
fn commit_closure_rollback_and_history() {
    let mut engine = chain();
    let tx = Transaction::from_ops(vec![TxOp::set_value("a", Value::Int(7))]).unwrap();
    let report = engine.commit(&tx).unwrap();
    assert_eq!(report.recomputed.len(), 2);
    assert_eq!(report.dirty.len(), 3);
    assert_eq!(report.changes.len(), 3);
    assert_eq!(
        engine.graph().get_by_label("c").unwrap().value(),
        Some(&Value::Int(7))
    );

    let tx = Transaction::from_ops(vec![TxOp::set_value("a", Value::Str("no".into()))]).unwrap();
    let error = engine.commit(&tx).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Eval);
    assert_eq!(engine.stats().failures, 1);
    assert_eq!(
        engine.graph().get_by_label("c").unwrap().value(),
        Some(&Value::Int(7))
    );

    for value in 0..70 {
        let tx = Transaction::from_ops(vec![TxOp::set_value("a", Value::Int(value))]).unwrap();
        engine.commit(&tx).unwrap();
    }
    assert_eq!(
        engine.history().len(),
        weave_core::limits::MAX_REPORT_HISTORY
    );
    assert!(engine.last_report().is_some());
    assert!(engine.graph().check_invariants().is_ok());
}

#[test]
fn cache_hits_are_semantically_invisible_and_traces_stable() {
    let sequence = |engine: &mut Engine| {
        let tx = Transaction::from_ops(vec![TxOp::set_value("a", Value::Int(9))]).unwrap();
        let first = engine.commit(&tx).unwrap().trace;
        let tx = Transaction::from_ops(vec![TxOp::set_value("a", Value::Int(2))]).unwrap();
        let second = engine.commit(&tx).unwrap().trace;
        (first, second)
    };
    let mut plain = chain();
    let mut cached = {
        let mut engine = Engine::with_cache(CacheConfig::memory()).unwrap();
        let tx = Transaction::from_ops(vec![
            TxOp::add("a", Recipe::Const, vec![]),
            TxOp::set_value("a", Value::Int(2)),
            TxOp::add("b", Recipe::Mul, vec![NodeRef::label("a")]),
            TxOp::add("c", Recipe::Add, vec![NodeRef::label("b")]),
        ])
        .unwrap();
        engine.commit(&tx).unwrap();
        engine
    };
    assert_eq!(sequence(&mut plain), sequence(&mut cached));
    assert!(!cached.last_report().unwrap().cache_hits.is_empty());
    let temperatures = |engine: &Engine| {
        engine
            .graph()
            .iter()
            .map(|node| (node.label().to_string(), node.value().cloned()))
            .collect::<Vec<_>>()
    };
    assert_eq!(temperatures(&plain), temperatures(&cached));
}

#[test]
fn dynamic_select_and_rebuild() {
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
    ])
    .unwrap();
    engine.commit(&tx).unwrap();
    let pick = engine.graph().get_by_label("pick").unwrap().id();
    let tx = Transaction::from_ops(vec![TxOp::set_value("right", Value::Int(99))]).unwrap();
    let report = engine.commit(&tx).unwrap();
    assert!(!report.dirty.contains(&pick));
    let tx = Transaction::from_ops(vec![TxOp::set_value("cond", Value::Bool(false))]).unwrap();
    engine.commit(&tx).unwrap();
    assert_eq!(
        engine.graph().get(pick).unwrap().value(),
        Some(&Value::Int(99))
    );
    let report = engine.rebuild().unwrap();
    assert!(report.changes.is_empty());
    assert!(engine.graph().check_invariants().is_ok());
}
