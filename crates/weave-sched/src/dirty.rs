//! Dirty planning.
//!
//! Invalidation follows observed dependency edges. The affected closure is the
//! set of nodes that may read a changed node, transitively. Evaluation order is
//! the declared topological order, deterministic by node id.

use std::collections::BTreeSet;
use weave_core::error::{Error, ErrorKind, Result};
use weave_core::{Graph, NodeId};

/// A validated recomputation plan.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DirtyPlan {
    /// Affected nodes, including changed input roots.
    pub dirty: BTreeSet<NodeId>,
    /// Affected nodes in deterministic declared topological order.
    pub order: Vec<NodeId>,
}

impl DirtyPlan {
    /// Number of affected nodes.
    pub fn len(&self) -> usize {
        self.dirty.len()
    }

    /// True when nothing is affected.
    pub fn is_empty(&self) -> bool {
        self.dirty.is_empty()
    }
}

/// Compute the affected closure of `roots` and order it for evaluation.
pub fn plan(graph: &Graph, roots: &[NodeId]) -> Result<DirtyPlan> {
    let dirty = graph.propagate(roots);
    if dirty.is_empty() {
        return Ok(DirtyPlan::default());
    }
    let topo = graph.topo_order()?;
    let order: Vec<NodeId> = topo.into_iter().filter(|id| dirty.contains(id)).collect();
    if order.len() != dirty.len() {
        return Err(Error::new(
            ErrorKind::Corrupt,
            "dirty closure contains nodes outside the graph",
        ));
    }
    Ok(DirtyPlan { dirty, order })
}

/// Plan a full rebuild: every node, in topological order.
pub fn plan_all(graph: &Graph) -> Result<DirtyPlan> {
    let dirty: BTreeSet<NodeId> = graph.ids().into_iter().collect();
    let order = graph.topo_order()?;
    Ok(DirtyPlan { dirty, order })
}

/// Order a dirty set against a graph. Used by tests to independently verify the
/// declared topological property.
pub fn order_for(graph: &Graph, dirty: &BTreeSet<NodeId>) -> Result<Vec<NodeId>> {
    let topo = graph.topo_order()?;
    Ok(topo.into_iter().filter(|id| dirty.contains(id)).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use weave_core::{NodeSpec, Recipe, Value};

    fn diamond() -> (Graph, NodeId, NodeId, NodeId, NodeId, NodeId) {
        let mut graph = Graph::new();
        let a = graph
            .add(NodeSpec::new("a", Recipe::Const, vec![]).unwrap())
            .unwrap();
        let b = graph
            .add(NodeSpec::new("b", Recipe::Add, vec![a]).unwrap())
            .unwrap();
        let c = graph
            .add(NodeSpec::new("c", Recipe::Mul, vec![a]).unwrap())
            .unwrap();
        let d = graph
            .add(NodeSpec::new("d", Recipe::Add, vec![b, c]).unwrap())
            .unwrap();
        let e = graph
            .add(NodeSpec::new("e", Recipe::Const, vec![]).unwrap())
            .unwrap();
        graph.replace_deps(b, vec![a]).unwrap();
        graph.replace_deps(c, vec![a]).unwrap();
        graph.replace_deps(d, vec![b, c]).unwrap();
        (graph, a, b, c, d, e)
    }

    #[test]
    fn closure_and_order_are_exact() {
        let (graph, a, b, c, d, _) = diamond();
        let plan = plan(&graph, &[a]).unwrap();
        assert_eq!(plan.dirty, BTreeSet::from([a, b, c, d]));
        let positions: Vec<usize> = [a, b, c, d]
            .iter()
            .map(|id| plan.order.iter().position(|x| x == id).unwrap())
            .collect();
        assert!(positions[0] < positions[1]);
        assert!(positions[0] < positions[2]);
        assert!(positions[1] < positions[3]);
        assert!(positions[2] < positions[3]);
    }

    #[test]
    fn unrelated_roots_are_not_included() {
        let (graph, a, b, c, d, e) = diamond();
        graph.propagate(&[a]);
        let plan = plan(&graph, &[e]).unwrap();
        assert_eq!(plan.dirty, BTreeSet::from([e]));
        for node in [a, b, c, d] {
            assert!(!plan.dirty.contains(&node));
        }
    }

    #[test]
    fn no_roots_is_empty() {
        let (graph, ..) = diamond();
        let plan = plan(&graph, &[]).unwrap();
        assert!(plan.is_empty());
    }

    #[test]
    fn plan_all_contains_every_node() {
        let (graph, ..) = diamond();
        let plan = plan_all(&graph).unwrap();
        assert_eq!(plan.len(), 5);
        assert_eq!(plan.order.len(), 5);
    }

    #[test]
    fn set_value_roots_propagate() {
        let (mut graph, a, b, c, d, _) = diamond();
        graph.set_value(a, Value::Int(2)).unwrap();
        let plan = plan(&graph, &[a]).unwrap();
        assert_eq!(plan.dirty, BTreeSet::from([a, b, c, d]));
    }
}
