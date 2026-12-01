//! Benchmark graph builders. All graphs are ordinary public Weave graphs.

#![forbid(unsafe_code)]

use weave_core::{Graph, NodeId, NodeSpec, Recipe, Value};

/// Linear chain of `nodes` computed additions over one const input.
///
/// Editing the first input recomputes the whole chain; the last node's value is
/// the input plus `nodes`.
pub fn chain(nodes: usize) -> (Graph, NodeId) {
    let mut graph = Graph::new();
    let input = graph
        .add(NodeSpec::new("input", Recipe::Const, vec![]).unwrap())
        .unwrap();
    graph.set_value(input, Value::Int(1)).unwrap();
    let mut previous = input;
    for index in 0..nodes {
        previous = graph
            .add(NodeSpec::new(format!("chain-{index}"), Recipe::Add, vec![previous]).unwrap())
            .unwrap();
    }
    (graph, input)
}

/// One input feeding `width` independent computed nodes.
///
/// Each computed node also reads a distinct const, so cache keys differ. This
/// makes the graph suitable for both fan-out recomputation and cache tests.
pub fn star(width: usize) -> (Graph, NodeId) {
    let mut graph = Graph::new();
    let input = graph
        .add(NodeSpec::new("input", Recipe::Const, vec![]).unwrap())
        .unwrap();
    graph.set_value(input, Value::Int(1)).unwrap();
    let mut offsets = Vec::with_capacity(width);
    for index in 0..width {
        let offset = graph
            .add(NodeSpec::new(format!("offset-{index}"), Recipe::Const, vec![]).unwrap())
            .unwrap();
        graph
            .set_value(offset, Value::Int(index as i64 + 1))
            .unwrap();
        offsets.push(offset);
    }
    for (index, offset) in offsets.into_iter().enumerate() {
        graph
            .add(NodeSpec::new(format!("out-{index}"), Recipe::Add, vec![input, offset]).unwrap())
            .unwrap();
    }
    (graph, input)
}

/// A three-level DAG with dynamic selects.
pub fn dynamic_layers(width: usize) -> (Graph, NodeId) {
    let mut graph = Graph::new();
    let cond = graph
        .add(NodeSpec::new("cond", Recipe::Const, vec![]).unwrap())
        .unwrap();
    graph.set_value(cond, Value::Bool(true)).unwrap();
    let input = graph
        .add(NodeSpec::new("input", Recipe::Const, vec![]).unwrap())
        .unwrap();
    graph.set_value(input, Value::Int(2)).unwrap();
    let mut previous = Vec::new();
    for index in 0..width {
        let left = graph
            .add(NodeSpec::new(format!("left-{index}"), Recipe::Add, vec![input]).unwrap())
            .unwrap();
        let right = graph
            .add(NodeSpec::new(format!("right-{index}"), Recipe::Mul, vec![input]).unwrap())
            .unwrap();
        let pick = graph
            .add(
                NodeSpec::new(
                    format!("pick-{index}"),
                    Recipe::Select,
                    vec![cond, left, right],
                )
                .unwrap(),
            )
            .unwrap();
        previous.push(pick);
    }
    let Some(mut total) = previous.first().copied() else {
        return (graph, input);
    };
    for (index, pick) in previous.iter().enumerate().skip(1) {
        total = graph
            .add(NodeSpec::new(format!("join-{index}"), Recipe::Add, vec![total, *pick]).unwrap())
            .unwrap();
    }
    (graph, input)
}
