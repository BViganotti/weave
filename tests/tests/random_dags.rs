//! Acceptance: 1,000 random DAGs, incremental state must equal a full rebuild,
//! and every commit must recompute exactly the observed dependency closure.

use std::collections::BTreeSet;
use weave_core::{NodeId, Transaction, TxOp, Value};
use weave_sched::Engine;
use weave_tests::{change_stream, computed_closure, random_dag};

fn sorted(set: &BTreeSet<NodeId>) -> Vec<NodeId> {
    set.iter().copied().collect()
}

fn sorted_vec(mut values: Vec<NodeId>) -> Vec<NodeId> {
    values.sort_unstable();
    values
}

#[test]
fn thousand_random_dags_match_full_rebuild_and_closure() {
    for seed in 0..1000u64 {
        let dag = random_dag(seed);
        let mut engine = Engine::from_graph(dag.graph.clone()).unwrap_or_else(|error| {
            panic!("seed {seed}: initial graph rejected: {error}");
        });
        let initial = engine
            .rebuild()
            .unwrap_or_else(|error| panic!("seed {seed}: initial rebuild failed: {error}"));
        assert_eq!(
            initial.changes.len(),
            dag.computed.len(),
            "seed {seed}: initial evaluation should produce every computed value"
        );
        for node in engine.graph().iter() {
            assert!(
                node.value().is_some(),
                "seed {seed}: node {} has no value after rebuild",
                node.label()
            );
        }

        let mut rng = weave_tests::Rng::new(seed ^ 0x1234_5678_9abc_def0);
        let mut edited_bool = false;
        for step in 0..8 {
            let use_bool = !dag.bool_inputs.is_empty() && !edited_bool && rng.percent(30);
            let (node, new_value) = if use_bool {
                edited_bool = true;
                let node = dag.bool_inputs[rng.below(dag.bool_inputs.len())];
                let value = rng.percent(50);
                (node, Value::Bool(value))
            } else {
                let node = dag.int_inputs[rng.below(dag.int_inputs.len())];
                let value = Value::Int(rng.below(41) as i64);
                (node, value)
            };
            let before = engine.graph().clone();
            let old = before.get(node).and_then(|node| node.value()).cloned();
            let expected: BTreeSet<NodeId> = if old.as_ref() == Some(&new_value) {
                BTreeSet::new()
            } else {
                before.propagate(&[node])
            };
            let expected_computed = if expected.is_empty() {
                BTreeSet::new()
            } else {
                computed_closure(&before, &[node])
            };

            let tx = Transaction::from_ops(vec![TxOp::set_value(node, new_value.clone())]).unwrap();
            let report = engine
                .commit(&tx)
                .unwrap_or_else(|error| panic!("seed {seed} step {step}: commit failed: {error}"));

            assert_eq!(
                report.dirty,
                sorted(&expected),
                "seed {seed} step {step}: dirty closure mismatch"
            );
            assert_eq!(
                sorted_vec(report.recomputed.clone()),
                sorted(&expected_computed),
                "seed {seed} step {step}: recompute set must equal computed closure"
            );
            assert!(
                report.cache_hits.is_empty(),
                "seed {seed} step {step}: no cache should be active"
            );
            assert_eq!(
                report.recomputed.len(),
                expected_computed.len(),
                "seed {seed} step {step}: recompute count"
            );

            // Evaluation order must respect declared inputs inside the closure.
            let topo = engine.graph().topo_order().unwrap();
            let mut positions = std::collections::BTreeMap::new();
            for (index, id) in topo.iter().enumerate() {
                positions.insert(*id, index);
            }
            for (index, id) in report.order.iter().enumerate() {
                for input in engine.graph().get(*id).unwrap().inputs() {
                    if let Some(input_index) =
                        report.order.iter().position(|candidate| candidate == input)
                    {
                        assert!(
                            input_index < index,
                            "seed {seed} step {step}: input {} evaluated after dependent {}",
                            input,
                            id
                        );
                    }
                }
            }

            for change in &report.changes {
                let current = engine
                    .graph()
                    .get(change.node)
                    .and_then(|node| node.value());
                assert_eq!(
                    current,
                    change.new.as_ref(),
                    "seed {seed} step {step}: report change does not match graph"
                );
            }
            assert!(
                engine.graph().check_invariants().is_ok(),
                "seed {seed} step {step}: invariants"
            );
        }

        // The independent reference is a fresh engine over the final graph,
        // evaluated from scratch with no cache. Values and edges must match.
        let mut reference = Engine::from_graph(engine.graph().clone()).unwrap();
        let full = reference.rebuild().unwrap();
        assert!(
            full.changes.is_empty(),
            "seed {seed}: full rebuild disagreed about {} value(s)",
            full.changes.len()
        );
        for node in engine.graph().iter() {
            let other = reference
                .graph()
                .get(node.id())
                .unwrap_or_else(|| panic!("seed {seed}: reference lost node {}", node.label()));
            assert_eq!(
                node.value(),
                other.value(),
                "seed {seed}: value mismatch for {}",
                node.label()
            );
            assert_eq!(
                node.deps(),
                other.deps(),
                "seed {seed}: observed deps mismatch for {}",
                node.label()
            );
        }
        assert!(reference.graph().check_invariants().is_ok());
    }
}

#[test]
fn deterministic_traces_for_replayed_histories() {
    for seed in 0..60u64 {
        let dag = random_dag(seed ^ 0xfeed_face_dead_beef);
        let changes = change_stream(seed, &dag.int_inputs, 6);

        let run = || {
            let mut engine = Engine::from_graph(dag.graph.clone()).unwrap();
            let mut traces = vec![engine.rebuild().unwrap().trace];
            for (id, value) in &changes {
                let tx =
                    Transaction::from_ops(vec![TxOp::set_value(*id, Value::Int(*value))]).unwrap();
                traces.push(engine.commit(&tx).unwrap().trace);
            }
            traces
        };
        let first = run();
        let second = run();
        assert_eq!(first, second, "seed {seed}: traces diverged");
    }
}

#[test]
fn dynamic_branches_change_observed_edges() {
    for seed in 0..80u64 {
        let dag = random_dag(seed ^ 0x7777_1111_2222_3333);
        if dag.bool_inputs.is_empty() {
            continue;
        }
        let mut engine = Engine::from_graph(dag.graph.clone()).unwrap();
        engine.rebuild().unwrap();
        let selects: Vec<_> = engine
            .graph()
            .iter()
            .filter(|node| node.recipe() == weave_core::Recipe::Select)
            .map(|node| node.id())
            .collect();
        if selects.is_empty() {
            continue;
        }
        for round in 0..4 {
            let target = selects[(seed as usize + round) % selects.len()];
            let cond = engine.graph().get(target).unwrap().inputs()[0];
            let old = engine
                .graph()
                .get(cond)
                .unwrap()
                .value()
                .and_then(|value| match value {
                    Value::Bool(value) => Some(*value),
                    _ => None,
                })
                .unwrap();
            let tx = Transaction::from_ops(vec![TxOp::set_value(cond, Value::Bool(!old))]).unwrap();
            let report = engine.commit(&tx).unwrap();
            assert!(report.dirty.contains(&cond));
            for id in &selects {
                let node = engine.graph().get(*id).unwrap();
                if node.inputs()[0] == cond {
                    assert!(node.deps().len() <= 2);
                    assert!(
                        node.deps().contains(&cond),
                        "select {} lost its condition edge",
                        node.label()
                    );
                }
            }
        }
    }
}
