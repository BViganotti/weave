//! Golden end-to-end results for every built-in recipe through transactions.

use std::collections::BTreeSet;
use weave_core::{NodeRef, Recipe, Transaction, TxOp, Value};
use weave_sched::Engine;

fn n(label: &str) -> NodeRef {
    NodeRef::label(label)
}

#[test]
fn every_recipe_evaluates_with_golden_values() {
    let tx = Transaction::from_ops(vec![
        TxOp::add("i2", Recipe::Const, vec![]),
        TxOp::set_value("i2", Value::Int(2)),
        TxOp::add("i3", Recipe::Const, vec![]),
        TxOp::set_value("i3", Value::Int(3)),
        TxOp::add("i2b", Recipe::Const, vec![]),
        TxOp::set_value("i2b", Value::Int(2)),
        TxOp::add("i4", Recipe::Const, vec![]),
        TxOp::set_value("i4", Value::Int(4)),
        TxOp::add("i1", Recipe::Const, vec![]),
        TxOp::set_value("i1", Value::Int(1)),
        TxOp::add("neg2", Recipe::Const, vec![]),
        TxOp::set_value("neg2", Value::Int(-2)),
        TxOp::add("s1", Recipe::Const, vec![]),
        TxOp::set_value("s1", Value::Str("ab".into())),
        TxOp::add("s2", Recipe::Const, vec![]),
        TxOp::set_value("s2", Value::Str("CD".into())),
        TxOp::add("t", Recipe::Const, vec![]),
        TxOp::set_value("t", Value::Bool(true)),
        TxOp::add("f", Recipe::Const, vec![]),
        TxOp::set_value("f", Value::Bool(false)),
        TxOp::add("notes", Recipe::Const, vec![]),
        TxOp::set_value("notes", Value::Str("x".into())),
        TxOp::add("add", Recipe::Add, vec![n("i2"), n("i3")]),
        TxOp::add("sub", Recipe::Sub, vec![n("i2"), n("i3")]),
        TxOp::add("mul", Recipe::Mul, vec![n("i2"), n("i3")]),
        TxOp::add("div", Recipe::Div, vec![n("i2"), n("i3")]),
        TxOp::add("rem", Recipe::Rem, vec![n("i3"), n("i2")]),
        TxOp::add("neg", Recipe::Neg, vec![n("i2")]),
        TxOp::add("abs", Recipe::Abs, vec![n("neg2")]),
        TxOp::add("min", Recipe::Min, vec![n("i2"), n("i3")]),
        TxOp::add("max", Recipe::Max, vec![n("i2"), n("i3")]),
        TxOp::add("eq", Recipe::Eq, vec![n("i2"), n("i2b")]),
        TxOp::add("ne", Recipe::Ne, vec![n("i2"), n("i3")]),
        TxOp::add("lt", Recipe::Lt, vec![n("i2"), n("i3")]),
        TxOp::add("le", Recipe::Le, vec![n("i2"), n("i3")]),
        TxOp::add("gt", Recipe::Gt, vec![n("i2"), n("i3")]),
        TxOp::add("ge", Recipe::Ge, vec![n("i2"), n("i3")]),
        TxOp::add("and", Recipe::And, vec![n("f"), n("t")]),
        TxOp::add("or", Recipe::Or, vec![n("t"), n("f")]),
        TxOp::add("not", Recipe::Not, vec![n("f")]),
        TxOp::add("concat", Recipe::Concat, vec![n("s1"), n("s2")]),
        TxOp::add("len", Recipe::Len, vec![n("s1")]),
        TxOp::add("slice", Recipe::Slice, vec![n("s1"), n("i1"), n("i2")]),
        TxOp::add("upper", Recipe::Upper, vec![n("s1")]),
        TxOp::add("lower", Recipe::Lower, vec![n("s2")]),
        TxOp::add("list", Recipe::List, vec![n("i2"), n("i3")]),
        TxOp::add("index", Recipe::Index, vec![n("list"), n("i1")]),
        TxOp::add("sum", Recipe::Sum, vec![n("list")]),
        TxOp::add("count", Recipe::Count, vec![n("list")]),
        TxOp::add("any", Recipe::Any, vec![n("list")]),
        TxOp::add("all", Recipe::All, vec![n("list")]),
        TxOp::add("select", Recipe::Select, vec![n("t"), n("s1"), n("s2")]),
        TxOp::add("clamp", Recipe::Clamp, vec![n("i3"), n("i2"), n("i4")]),
        TxOp::add("row", Recipe::Add, vec![n("i2")]),
        TxOp::add("col", Recipe::Mul, vec![n("i3")]),
        TxOp::add("total", Recipe::Add, vec![n("row"), n("col")]),
    ])
    .unwrap();
    let mut engine = Engine::new();
    engine.commit(&tx).unwrap();

    let expected = [
        ("add", Value::Int(5)),
        ("sub", Value::Int(-1)),
        ("mul", Value::Int(6)),
        ("div", Value::Float(2.0 / 3.0)),
        ("rem", Value::Int(1)),
        ("neg", Value::Int(-2)),
        ("abs", Value::Int(2)),
        ("min", Value::Int(2)),
        ("max", Value::Int(3)),
        ("eq", Value::Bool(true)),
        ("ne", Value::Bool(true)),
        ("lt", Value::Bool(true)),
        ("le", Value::Bool(true)),
        ("gt", Value::Bool(false)),
        ("ge", Value::Bool(false)),
        ("and", Value::Bool(false)),
        ("or", Value::Bool(true)),
        ("not", Value::Bool(true)),
        ("concat", Value::Str("abCD".into())),
        ("len", Value::Int(2)),
        ("slice", Value::Str("b".into())),
        ("upper", Value::Str("AB".into())),
        ("lower", Value::Str("cd".into())),
        ("list", Value::List(vec![Value::Int(2), Value::Int(3)])),
        ("index", Value::Int(3)),
        ("sum", Value::Int(5)),
        ("count", Value::Int(2)),
        ("any", Value::Bool(true)),
        ("all", Value::Bool(true)),
        ("select", Value::Str("ab".into())),
        ("clamp", Value::Int(3)),
        ("total", Value::Int(5)),
    ];
    for (label, value) in expected {
        assert_eq!(
            engine.graph().get_by_label(label).unwrap().value(),
            Some(&value),
            "{label}"
        );
    }

    let recipes: BTreeSet<&str> = engine
        .graph()
        .iter()
        .map(|node| node.recipe().name())
        .collect();
    assert!(recipes.contains("const"));
    assert_eq!(recipes.len(), 32, "all recipe variants should be covered");

    // Short-circuit edges are genuinely dynamic.
    let and_node = engine.graph().get_by_label("and").unwrap();
    assert_eq!(and_node.deps().len(), 1);
    let or_node = engine.graph().get_by_label("or").unwrap();
    assert_eq!(or_node.deps().len(), 1);
    let select = engine.graph().get_by_label("select").unwrap();
    assert_eq!(select.deps().len(), 2);
    assert!(!select
        .deps()
        .contains(&engine.graph().get_by_label("s2").unwrap().id()));
}
