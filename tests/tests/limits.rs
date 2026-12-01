//! Hard-limit acceptance tests. Limits must return typed errors, never panic or
//! leave partial state.

use weave_core::codec::encode_value;
use weave_core::{ErrorKind, Graph, NodeRef, NodeSpec, Recipe, Transaction, TxOp, Value};
use weave_query::{ObserverHub, QueryKind, QuerySet};
use weave_sched::Engine;

#[test]
fn graph_limits_are_exact() {
    let mut graph = Graph::new();
    for index in 0..weave_core::limits::MAX_NODES {
        graph
            .add(NodeSpec::new(format!("n{index}"), Recipe::Const, vec![]).unwrap())
            .unwrap();
    }
    let error = graph
        .add(NodeSpec::new("overflow", Recipe::Const, vec![]).unwrap())
        .unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Limit);

    let long = "x".repeat(weave_core::limits::MAX_LABEL_LEN + 1);
    assert_eq!(
        NodeSpec::new(long, Recipe::Const, vec![])
            .unwrap_err()
            .kind(),
        ErrorKind::Limit
    );
}

#[test]
fn node_input_and_transaction_limits() {
    let mut graph = Graph::new();
    let a = graph
        .add(NodeSpec::new("a", Recipe::Const, vec![]).unwrap())
        .unwrap();
    let inputs: Vec<NodeRef> = (0..=weave_core::limits::MAX_INPUTS)
        .map(|_| NodeRef::id(a))
        .collect();
    let error = Transaction::from_ops(vec![TxOp::Add {
        label: "wide".into(),
        recipe: Recipe::List,
        inputs,
    }])
    .unwrap();
    assert!(graph.apply_transaction(&error).is_err());

    let ops: Vec<TxOp> = (0..=weave_core::limits::MAX_TX_OPS)
        .map(|index| TxOp::add(format!("t{index}"), Recipe::Const, vec![]))
        .collect();
    assert_eq!(
        Transaction::from_ops(ops).unwrap_err().kind(),
        ErrorKind::Limit
    );
}

#[test]
fn value_limits_are_exact() {
    let limits = [
        (
            Value::Str("x".repeat(weave_core::limits::MAX_STRING_LEN + 1)),
            true,
        ),
        (
            Value::Blob(vec![0; weave_core::limits::MAX_BLOB_LEN + 1]),
            true,
        ),
        (
            Value::List(vec![Value::Int(0); weave_core::limits::MAX_LIST_LEN + 1]),
            true,
        ),
        (
            Value::List(vec![Value::Int(0); weave_core::limits::MAX_LIST_LEN]),
            false,
        ),
    ];
    for (value, should_fail) in limits {
        let error = value.validate();
        assert_eq!(error.is_err(), should_fail);
        assert_eq!(encode_value(&value).is_err(), should_fail);
    }
    let mut deep = Value::Int(1);
    for _ in 0..=weave_core::limits::MAX_VALUE_DEPTH {
        deep = Value::List(vec![deep]);
    }
    assert_eq!(deep.validate().unwrap_err().kind(), ErrorKind::Limit);
}

#[test]
fn query_and_observer_limits() {
    let mut engine = Engine::new();
    let tx = Transaction::from_ops(vec![
        TxOp::add("a", Recipe::Const, vec![]),
        TxOp::set_value("a", Value::Int(1)),
    ])
    .unwrap();
    engine.commit(&tx).unwrap();
    let a = engine.graph().get_by_label("a").unwrap().id();
    let mut queries = QuerySet::new().with_limit(2);
    queries
        .add("a", QueryKind::Sum, vec![a], engine.graph(), 1)
        .unwrap();
    queries
        .add("b", QueryKind::Sum, vec![a], engine.graph(), 1)
        .unwrap();
    assert_eq!(
        queries
            .add("c", QueryKind::Sum, vec![a], engine.graph(), 1)
            .unwrap_err()
            .kind(),
        ErrorKind::Limit
    );

    let mut hub = ObserverHub::new().with_limits(2, 2);
    hub.subscribe(None).unwrap();
    hub.subscribe(None).unwrap();
    assert_eq!(hub.subscribe(None).unwrap_err().kind(), ErrorKind::Limit);
}

#[test]
fn engine_failures_at_limits_preserve_generation() {
    let mut engine = Engine::new();
    let tx = Transaction::from_ops(vec![
        TxOp::add("a", Recipe::Const, vec![]),
        TxOp::set_value("a", Value::Int(1)),
    ])
    .unwrap();
    engine.commit(&tx).unwrap();
    let generation = engine.generation();
    let tx = Transaction::from_ops(vec![TxOp::set_value(
        "a",
        Value::Str("x".repeat(weave_core::limits::MAX_STRING_LEN + 1)),
    )])
    .unwrap();
    assert_eq!(engine.commit(&tx).unwrap_err().kind(), ErrorKind::Limit);
    assert_eq!(engine.generation(), generation);
    assert!(engine.graph().check_invariants().is_ok());
}
