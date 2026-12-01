//! Iterative, deterministic cycle diagnostics.
//!
//! Core graph mutations already reject declared cycles. The scheduler keeps this
//! independent guard as defense in depth and to produce a readable cycle path
//! for the Studio and the health endpoint. No recursion is used, so a malicious
//! depth cannot overflow the stack.

use std::collections::BTreeMap;
use weave_core::error::{Error, ErrorKind, Result};
use weave_core::{Graph, NodeId};

/// Build the declared-input adjacency map for a graph.
pub fn graph_edges(graph: &Graph) -> BTreeMap<NodeId, Vec<NodeId>> {
    graph
        .iter()
        .map(|node| (node.id(), node.inputs().to_vec()))
        .collect()
}

/// Find one deterministic cycle, if any. The returned path repeats the first
/// node at the end (a self-loop is `[id, id]`).
pub fn find_cycle(edges: &BTreeMap<NodeId, Vec<NodeId>>) -> Option<Vec<NodeId>> {
    let mut color: BTreeMap<NodeId, u8> = edges.keys().map(|id| (*id, 0u8)).collect();
    for start in edges.keys() {
        if color.get(start).copied().unwrap_or(0) != 0 {
            continue;
        }
        let mut stack: Vec<(NodeId, usize)> = vec![(*start, 0)];
        let mut path: Vec<NodeId> = vec![*start];
        color.insert(*start, 1);
        while let Some((node, index)) = stack.last_mut() {
            let deps = edges.get(node).map(Vec::as_slice).unwrap_or(&[]);
            if *index < deps.len() {
                let dep = deps[*index];
                *index += 1;
                // Unknown nodes are treated as leaves.
                let dep_color = match color.get(&dep) {
                    Some(value) => *value,
                    None => continue,
                };
                match dep_color {
                    0 => {
                        color.insert(dep, 1);
                        path.push(dep);
                        stack.push((dep, 0));
                    }
                    1 => {
                        if let Some(position) = path.iter().position(|id| *id == dep) {
                            let mut cycle: Vec<NodeId> = path[position..].to_vec();
                            cycle.push(dep);
                            return Some(cycle);
                        }
                    }
                    _ => {}
                }
            } else {
                let done = *node;
                color.insert(done, 2);
                path.pop();
                stack.pop();
            }
        }
    }
    None
}

/// Validate a declared graph has no cycles.
pub fn check_acyclic(graph: &Graph) -> Result<()> {
    let edges = graph_edges(graph);
    if let Some(cycle) = find_cycle(&edges) {
        let rendered: Vec<String> = cycle.iter().map(|id| id.get().to_string()).collect();
        return Err(Error::new(
            ErrorKind::Cycle,
            format!("dependency cycle: {}", rendered.join(" -> ")),
        )
        .with_path(cycle));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use weave_core::{NodeSpec, Recipe};

    #[test]
    fn acyclic_graph_passes() {
        let mut graph = Graph::new();
        let a = graph
            .add(NodeSpec::new("a", Recipe::Const, vec![]).unwrap())
            .unwrap();
        let b = graph
            .add(NodeSpec::new("b", Recipe::Add, vec![a]).unwrap())
            .unwrap();
        graph.replace_deps(b, vec![a]).unwrap();
        assert!(check_acyclic(&graph).is_ok());
    }

    #[test]
    fn detects_two_node_cycle_and_self_loop() {
        let mut edges = BTreeMap::new();
        let a = NodeId::from_raw(1);
        let b = NodeId::from_raw(2);
        edges.insert(a, vec![b]);
        edges.insert(b, vec![a]);
        let cycle = find_cycle(&edges).unwrap();
        assert_eq!(cycle, vec![a, b, a]);

        let mut self_loop = BTreeMap::new();
        self_loop.insert(a, vec![a]);
        assert_eq!(find_cycle(&self_loop).unwrap(), vec![a, a]);
    }

    #[test]
    fn detects_long_cycle_deterministically() {
        let mut edges = BTreeMap::new();
        let ids: Vec<NodeId> = (1..=8).map(NodeId::from_raw).collect();
        for (index, id) in ids.iter().enumerate() {
            edges.insert(*id, vec![ids[(index + 1) % ids.len()]]);
        }
        let first = find_cycle(&edges).unwrap();
        let second = find_cycle(&edges).unwrap();
        assert_eq!(first, second);
        assert_eq!(first.first(), first.last());
    }

    #[test]
    fn tail_into_cycle_is_not_mistaken_for_cycle_start() {
        let mut edges = BTreeMap::new();
        let tail = NodeId::from_raw(1);
        let a = NodeId::from_raw(2);
        let b = NodeId::from_raw(3);
        edges.insert(tail, vec![a]);
        edges.insert(a, vec![b]);
        edges.insert(b, vec![a]);
        let cycle = find_cycle(&edges).unwrap();
        assert_eq!(cycle, vec![a, b, a]);
    }

    #[test]
    fn deep_chain_does_not_recurse() {
        let mut graph = Graph::new();
        let mut previous = graph
            .add(NodeSpec::new("n0", Recipe::Const, vec![]).unwrap())
            .unwrap();
        for index in 1..200 {
            let id = graph
                .add(NodeSpec::new(format!("n{index}"), Recipe::Add, vec![previous]).unwrap())
                .unwrap();
            previous = id;
        }
        assert!(check_acyclic(&graph).is_ok());
    }
}
