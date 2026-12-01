//! Public API integration tests for weave-core.

use weave_core::codec::{decode_value, encode_value};
use weave_core::{ErrorKind, Graph, NodeId, NodeRef, NodeSpec, Recipe, Transaction, TxOp, Value};

#[test]
fn graph_and_transaction_public_flow() {
    let mut graph = Graph::new();
    let a = graph
        .add(NodeSpec::new("a", Recipe::Const, vec![]).unwrap())
        .unwrap();
    let b = graph
        .add(NodeSpec::new("b", Recipe::Const, vec![]).unwrap())
        .unwrap();
    let sum = graph
        .add(NodeSpec::new("sum", Recipe::Add, vec![a, b]).unwrap())
        .unwrap();
    graph.set_value(a, Value::Int(2)).unwrap();
    graph.set_value(b, Value::Int(5)).unwrap();
    graph.replace_deps(sum, vec![a, b]).unwrap();
    assert_eq!(graph.resolve("sum"), Some(sum));
    assert_eq!(graph.resolve(&sum.get().to_string()), Some(sum));
    assert_eq!(graph.topo_order().unwrap(), vec![a, b, sum]);
    assert_eq!(graph.propagate(&[a]).len(), 2);
    assert!(graph.check_invariants().is_ok());

    let transaction = Transaction::from_ops(vec![
        TxOp::SetValue {
            node: NodeRef::label("a"),
            value: Value::Int(10),
        },
        TxOp::Rename {
            node: NodeRef::id(sum),
            label: "total".into(),
        },
    ])
    .unwrap();
    let changes = graph.apply_transaction(&transaction).unwrap();
    assert_eq!(changes.values, vec![a]);
    assert_eq!(changes.renamed, vec![sum]);
    assert_eq!(graph.get_by_label("total").unwrap().id(), sum);
    assert_eq!(graph.value_bytes(), 8 * 2);
}

#[test]
fn failed_transaction_is_atomic() {
    let mut graph = Graph::new();
    let a = graph
        .add(NodeSpec::new("a", Recipe::Const, vec![]).unwrap())
        .unwrap();
    let before = graph.clone();
    let tx = Transaction::from_ops(vec![
        TxOp::set_value(a, Value::Int(8)),
        TxOp::add("b", Recipe::Add, vec![NodeRef::id(NodeId::from_raw(77))]),
    ])
    .unwrap();
    assert_eq!(
        graph.apply_transaction(&tx).unwrap_err().kind(),
        ErrorKind::NotFound
    );
    assert_eq!(
        graph.get(a).unwrap().value(),
        before.get(a).unwrap().value()
    );
    assert_eq!(graph.len(), before.len());
}

#[test]
fn cycles_and_self_inputs_are_rejected() {
    let mut graph = Graph::new();
    let a = graph
        .add(NodeSpec::new("a", Recipe::List, vec![]).unwrap())
        .unwrap();
    let b = graph
        .add(NodeSpec::new("b", Recipe::Add, vec![a]).unwrap())
        .unwrap();
    assert_eq!(
        graph.set_inputs(a, vec![b]).unwrap_err().kind(),
        ErrorKind::Cycle
    );
    assert_eq!(
        graph.set_inputs(a, vec![a]).unwrap_err().kind(),
        ErrorKind::Cycle
    );
    assert!(graph.check_invariants().is_ok());
}

#[test]
fn value_codec_public_roundtrip_and_limits() {
    let value = Value::List(vec![
        Value::Int(-3),
        Value::Float(0.125),
        Value::Str("héllo".into()),
        Value::Blob(vec![0, 255]),
        Value::Bool(true),
    ]);
    let encoded = encode_value(&value).unwrap();
    assert_eq!(decode_value(&encoded).unwrap(), value);
    assert!(decode_value(&encoded[..encoded.len() - 1]).is_err());
    assert!(encode_value(&Value::Float(f64::NAN)).is_err());
    assert!(
        Value::List(vec![Value::Int(1); weave_core::limits::MAX_LIST_LEN + 1])
            .validate()
            .is_err()
    );
}
