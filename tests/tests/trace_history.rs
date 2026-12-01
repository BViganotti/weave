//! Acceptance: deterministic traces and bounded report history.

use weave_core::{NodeRef, Recipe, Transaction, TxOp, Value};
use weave_sched::Engine;

fn setup() -> Engine {
    let mut engine = Engine::new();
    let tx = Transaction::from_ops(vec![
        TxOp::add("a", Recipe::Const, vec![]),
        TxOp::set_value("a", Value::Int(1)),
        TxOp::add("b", Recipe::Mul, vec![NodeRef::label("a")]),
        TxOp::add(
            "c",
            Recipe::Add,
            vec![NodeRef::label("b"), NodeRef::label("a")],
        ),
    ])
    .unwrap();
    engine.commit(&tx).unwrap();
    engine
}

fn replay(seed: u64) -> Vec<(u64, weave_cache::Hash)> {
    let mut engine = setup();
    let mut traces = vec![(engine.generation(), engine.last_report().unwrap().trace)];
    for step in 0..12 {
        let value = ((seed + step) % 17) as i64;
        let tx = Transaction::from_ops(vec![TxOp::set_value("a", Value::Int(value))]).unwrap();
        let report = engine.commit(&tx).unwrap();
        traces.push((report.seq, report.trace));
    }
    traces
}

#[test]
fn traces_replay_exactly_and_history_is_bounded() {
    assert_eq!(replay(3), replay(3));
    assert_ne!(replay(3), replay(4));

    let mut engine = setup();
    for index in 0..70 {
        let tx = Transaction::from_ops(vec![TxOp::set_value("a", Value::Int(index))]).unwrap();
        let report = engine.commit(&tx).unwrap();
        assert_ne!(report.trace, weave_cache::Hash::ZERO);
    }
    assert_eq!(
        engine.history().len(),
        weave_core::limits::MAX_REPORT_HISTORY
    );
    assert_eq!(engine.stats().commits, 71);
    assert_eq!(engine.generation(), 71);
    let last = engine.last_report().unwrap();
    assert_eq!(last.seq, 71);
    assert_eq!(last.kind, weave_sched::CommitKind::Commit);
}

#[test]
fn failed_commits_do_not_append_history_or_move_traces() {
    let mut engine = setup();
    let generation = engine.generation();
    let history = engine.history().len();
    let trace = engine.last_report().unwrap().trace;
    let tx = Transaction::from_ops(vec![TxOp::set_value("a", Value::Str("bad".into()))]).unwrap();
    assert!(engine.commit(&tx).is_err());
    assert_eq!(engine.generation(), generation);
    assert_eq!(engine.history().len(), history);
    assert_eq!(engine.last_report().unwrap().trace, trace);
    assert_eq!(engine.stats().failures, 1);
}

#[test]
fn audit_rebuild_reports_zero_changes_and_all_nodes_served() {
    let mut engine = setup();
    let report = engine.rebuild().unwrap();
    assert!(report.cache_hits.is_empty());
    assert_eq!(report.recomputed.len(), 2);
    assert!(report.changes.is_empty());
    assert_eq!(report.kind, weave_sched::CommitKind::Rebuild);
    assert_eq!(report.seq, engine.generation());
}
