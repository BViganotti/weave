//! Acceptance: malformed inputs fail cleanly. No input may panic, hang or leave
//! the engine partially mutated.

use std::panic::{catch_unwind, AssertUnwindSafe};
use weave_core::codec::decode_value;
use weave_core::{ErrorKind, NodeId, NodeRef, Recipe, Transaction, TxOp, Value};
use weave_sched::Engine;
use weave_studio::api;
use weave_studio::json;
use weave_tests::{random_bytes, Rng};

fn base_engine() -> Engine {
    let mut engine = Engine::new();
    let tx = Transaction::from_ops(vec![
        TxOp::add("a", Recipe::Const, vec![]),
        TxOp::set_value("a", Value::Int(2)),
        TxOp::add("b", Recipe::Const, vec![]),
        TxOp::set_value("b", Value::Int(3)),
        TxOp::add(
            "c",
            Recipe::Add,
            vec![NodeRef::label("a"), NodeRef::label("b")],
        ),
        TxOp::add(
            "d",
            Recipe::Add,
            vec![NodeRef::label("c"), NodeRef::label("a")],
        ),
    ])
    .unwrap();
    engine.commit(&tx).unwrap();
    engine
}

fn invalid_transaction(index: usize, engine: &Engine) -> weave_core::Result<Transaction> {
    let a = engine.graph().get_by_label("a").unwrap().id();
    let c = engine.graph().get_by_label("c").unwrap().id();
    let d = engine.graph().get_by_label("d").unwrap().id();
    let ops = match index % 20 {
        0 => vec![TxOp::set_value(c, Value::Int(1))],
        1 => vec![TxOp::set_value("missing", Value::Int(1))],
        2 => vec![TxOp::SetRecipe {
            node: NodeRef::id(c),
            recipe: Recipe::Select,
        }],
        3 => vec![TxOp::SetInputs {
            node: NodeRef::id(c),
            inputs: vec![NodeRef::id(c)],
        }],
        4 => vec![TxOp::SetInputs {
            node: NodeRef::id(c),
            inputs: vec![NodeRef::id(d)],
        }],
        5 => vec![TxOp::add("a", Recipe::Const, vec![])],
        6 => vec![TxOp::add(
            "unknown-input",
            Recipe::Add,
            vec![NodeRef::id(NodeId::from_raw(999_999))],
        )],
        7 => vec![TxOp::add("bad\nlabel", Recipe::Const, vec![])],
        8 => vec![TxOp::add("no-inputs", Recipe::Add, vec![])],
        9 => vec![TxOp::Rename {
            node: NodeRef::id(c),
            label: "a".into(),
        }],
        10 => vec![TxOp::Remove {
            node: NodeRef::id(a),
        }],
        11 => vec![TxOp::SetRecipe {
            node: NodeRef::id(d),
            recipe: Recipe::Const,
        }],
        12 => vec![TxOp::set_value(a, Value::Float(f64::NAN))],
        13 => vec![TxOp::set_value(
            a,
            Value::Str("x".repeat(weave_core::limits::MAX_STRING_LEN + 1)),
        )],
        14 => vec![TxOp::SetInputs {
            node: NodeRef::id(d),
            inputs: vec![],
        }],
        15 => vec![TxOp::SetInputs {
            node: NodeRef::id(d),
            inputs: vec![NodeRef::id(NodeId::from_raw(u64::MAX))],
        }],
        16 => vec![
            TxOp::SetRecipe {
                node: NodeRef::id(a),
                recipe: Recipe::List,
            },
            TxOp::SetInputs {
                node: NodeRef::id(a),
                inputs: vec![NodeRef::id(a)],
            },
        ],
        17 => vec![TxOp::add(
            "duplicate-inputs",
            Recipe::Add,
            vec![NodeRef::id(a), NodeRef::id(a)],
        )],
        18 => {
            let mut nested = Value::Int(1);
            for _ in 0..(weave_core::limits::MAX_VALUE_DEPTH + 3) {
                nested = Value::List(vec![nested]);
            }
            vec![
                TxOp::add("deep", Recipe::Const, vec![]),
                TxOp::set_value("deep", nested),
            ]
        }
        _ => vec![TxOp::add(
            "too-many",
            Recipe::List,
            (0..=weave_core::limits::MAX_INPUTS)
                .map(|_| NodeRef::id(a))
                .collect(),
        )],
    };
    Transaction::from_ops(ops)
}

#[test]
fn thousand_malformed_graph_edits_fail_cleanly() {
    let mut engine = base_engine();
    let generation = engine.generation();
    let mut rejected = 0usize;
    for index in 0..1000 {
        let result = catch_unwind(AssertUnwindSafe(|| {
            match invalid_transaction(index, &engine) {
                Ok(transaction) => engine.commit(&transaction).map(|_| ()),
                Err(error) => Err(error),
            }
        }));
        let outcome = result.unwrap_or_else(|_| panic!("graph case {index} panicked"));
        assert!(
            outcome.is_err(),
            "malformed graph case {index} was accepted"
        );
        assert_eq!(
            engine.generation(),
            generation,
            "case {index} changed generation"
        );
        assert!(
            engine.graph().check_invariants().is_ok(),
            "case {index} broke invariants"
        );
        rejected += 1;
    }
    assert_eq!(rejected, 1000);

    // Oversized and duplicate transaction lists are rejected before touching
    // the graph.
    let too_many: Vec<TxOp> = (0..=weave_core::limits::MAX_TX_OPS)
        .map(|index| TxOp::add(format!("t{index}"), Recipe::Const, vec![]))
        .collect();
    assert!(Transaction::from_ops(too_many).is_err());
    assert_eq!(engine.generation(), generation);
}

#[test]
fn thousand_random_json_inputs_never_panic() {
    let mut parsed = 0usize;
    let mut rejected = 0usize;
    for seed in 0..1000u64 {
        let mut rng = Rng::new(seed);
        let len = (seed as usize * 37) % 2048;
        let mut bytes = random_bytes(seed, len);
        // Make a meaningful fraction look like JSON starts to exercise deeper
        // parser states rather than only the first byte check.
        match seed % 5 {
            0 => bytes.insert(0, b'{'),
            1 => bytes.insert(0, b'['),
            2 => {
                bytes.clear();
                bytes.extend_from_slice(br#"{"ops":[{"op":"set_value""#);
            }
            3 => {
                bytes.clear();
                let depth = 60 + rng.below(20);
                bytes.extend(std::iter::repeat(b'[').take(depth));
                bytes.push(b'1');
                bytes.extend(std::iter::repeat(b']').take(depth));
            }
            _ => {}
        }
        let outcome = catch_unwind(AssertUnwindSafe(|| {
            let parsed = json::parse(&bytes);
            match parsed {
                Ok(value) => {
                    let encoded = value.to_string();
                    assert!(json::parse(encoded.as_bytes()).is_ok());
                    if let Ok(transaction) = api::parse_transaction(&value) {
                        assert!(transaction.len() <= weave_core::limits::MAX_TX_OPS);
                    }
                    let _ = weave_studio::api::value_from_json(&value);
                    true
                }
                Err(_) => false,
            }
        }));
        match outcome {
            Ok(true) => parsed += 1,
            Ok(false) => rejected += 1,
            Err(_) => panic!("JSON seed {seed} panicked on {} bytes", bytes.len()),
        }
    }
    assert_eq!(parsed + rejected, 1000);
    assert!(rejected >= 900, "expected most random bytes to be invalid");
}

#[test]
fn thousand_random_codec_payloads_never_panic() {
    let mut accepted = 0;
    for seed in 0..1000u64 {
        let bytes = random_bytes(seed ^ 0xc0de_cafe, (seed as usize) % 512);
        let result = catch_unwind(AssertUnwindSafe(|| decode_value(&bytes)));
        match result {
            Ok(Ok(value)) => {
                value.validate().expect("decoded values validate");
                accepted += 1;
            }
            Ok(Err(_)) => {}
            Err(_) => panic!("codec seed {seed} panicked"),
        }
    }
    // Random bytes almost never form a valid value; the point is no panic.
    assert!(accepted <= 64);
}

#[test]
fn deeply_nested_and_truncated_documents_are_errors() {
    let deep = format!(
        "{}1{}",
        "[".repeat(weave_core::limits::MAX_JSON_DEPTH + 10),
        "]".repeat(weave_core::limits::MAX_JSON_DEPTH + 10)
    );
    assert!(json::parse(deep.as_bytes()).is_err());
    let valid = br#"{"a":[1,2,3],"b":"text"}"#;
    for cut in 0..valid.len() {
        let result = catch_unwind(AssertUnwindSafe(|| json::parse(&valid[..cut])));
        assert!(result.is_ok());
        assert!(result.unwrap().is_err(), "cut {cut} unexpectedly accepted");
    }
    assert!(weave_core::codec::encode_value(&Value::Float(f64::INFINITY)).is_err());
    assert_eq!(
        weave_core::codec::encode_value(&Value::Float(f64::INFINITY))
            .unwrap_err()
            .kind(),
        ErrorKind::InvalidValue
    );
}

#[test]
fn malformed_graph_construction_is_bounded() {
    use weave_core::{Graph, NodeSpec};
    let mut graph = Graph::new();
    assert!(NodeSpec::new("", Recipe::Const, vec![]).is_err());
    assert!(NodeSpec::new("x", Recipe::Add, vec![]).is_err());
    let a = graph
        .add(NodeSpec::new("a", Recipe::Const, vec![]).unwrap())
        .unwrap();
    assert!(graph
        .add(NodeSpec::new("self", Recipe::List, vec![NodeId::from_raw(2)]).unwrap())
        .is_err());
    assert!(graph.set_inputs(a, vec![a]).is_err());
    assert!(graph.set_value(a, Value::Float(f64::NAN)).is_err());
    assert!(graph.rename(a, "").is_err());
    assert!(graph.remove(a).is_ok());
    assert!(graph.get(a).is_none());
}

#[test]
fn repeated_invalid_commits_do_not_leak_state() {
    let mut engine = base_engine();
    let before = engine.graph().clone();
    for _ in 0..200 {
        let tx = Transaction::from_ops(vec![TxOp::set_value("c", Value::Int(1))]).unwrap();
        assert!(engine.commit(&tx).is_err());
    }
    assert_eq!(engine.graph().len(), before.len());
    for node in before.iter() {
        let after = engine.graph().get(node.id()).unwrap();
        assert_eq!(node.value(), after.value());
        assert_eq!(node.recipe(), after.recipe());
        assert_eq!(node.deps(), after.deps());
    }
    assert_eq!(engine.stats().failures, 200);
    assert!(engine.graph().check_invariants().is_ok());
}

#[test]
fn cycle_attempts_terminate_without_mutation() {
    let mut engine = base_engine();
    let a = engine.graph().get_by_label("a").unwrap().id();
    let c = engine.graph().get_by_label("c").unwrap().id();
    let d = engine.graph().get_by_label("d").unwrap().id();
    let generation = engine.generation();
    let tx = Transaction::from_ops(vec![
        TxOp::SetRecipe {
            node: NodeRef::id(a),
            recipe: Recipe::List,
        },
        TxOp::SetInputs {
            node: NodeRef::id(a),
            inputs: vec![NodeRef::id(d)],
        },
    ])
    .unwrap();
    let error = engine.commit(&tx).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cycle);
    assert_eq!(engine.generation(), generation);
    assert_eq!(engine.graph().get(a).unwrap().recipe(), Recipe::Const);
    assert_eq!(engine.graph().get(c).unwrap().value(), Some(&Value::Int(5)));

    let tx = Transaction::from_ops(vec![TxOp::SetInputs {
        node: NodeRef::id(d),
        inputs: vec![NodeRef::id(d)],
    }])
    .unwrap();
    assert_eq!(engine.commit(&tx).unwrap_err().kind(), ErrorKind::Cycle);
    assert_eq!(engine.generation(), generation);
}
