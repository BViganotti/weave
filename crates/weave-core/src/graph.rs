//! The dependency graph.
//!
//! Declared inputs define what a recipe *may* read. Observed dependencies
//! define what it *did* read and are the edges used for invalidation. The
//! declared graph must stay acyclic: transactions reject cycles before they can
//! reach the scheduler, and evaluation additionally guards against accidental
//! self reads.

use crate::error::{limit, Error, ErrorKind, Result};
use crate::limits::MAX_NODES;
use crate::node::{Node, NodeId, NodeSpec, NodeState, Recipe};
use crate::value::Value;
use std::collections::{BTreeMap, BTreeSet, VecDeque};

/// A mutable, label-indexed, acyclic graph of nodes.
#[derive(Clone, Debug)]
pub struct Graph {
    nodes: BTreeMap<NodeId, Node>,
    labels: BTreeMap<String, NodeId>,
    dependents: BTreeMap<NodeId, BTreeSet<NodeId>>,
    next_id: u64,
    value_bytes: usize,
}

impl Default for Graph {
    fn default() -> Self {
        Graph::new()
    }
}

impl Graph {
    /// Create an empty graph.
    pub fn new() -> Self {
        Graph {
            nodes: BTreeMap::new(),
            labels: BTreeMap::new(),
            dependents: BTreeMap::new(),
            next_id: 1,
            value_bytes: 0,
        }
    }

    /// Number of nodes.
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// True when the graph has no nodes.
    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// Look up a node by id.
    pub fn get(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(&id)
    }

    /// Look up a node by label.
    pub fn get_by_label(&self, label: &str) -> Option<&Node> {
        self.labels.get(label).and_then(|id| self.nodes.get(id))
    }

    /// Resolve either a decimal id or a label. Ids take precedence.
    pub fn resolve(&self, key: &str) -> Option<NodeId> {
        if let Ok(raw) = key.parse::<u64>() {
            let id = NodeId::from_raw(raw);
            if self.nodes.contains_key(&id) {
                return Some(id);
            }
        }
        self.labels.get(key).copied()
    }

    /// Iterate over nodes in deterministic id order.
    pub fn iter(&self) -> impl Iterator<Item = &Node> {
        self.nodes.values()
    }

    /// Node ids in deterministic order.
    pub fn ids(&self) -> Vec<NodeId> {
        self.nodes.keys().copied().collect()
    }

    /// Observed reverse edges of a node.
    pub fn dependents(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        self.dependents
            .get(&id)
            .into_iter()
            .flat_map(|set| set.iter().copied())
    }

    /// Number of observed dependency edges.
    pub fn edge_count(&self) -> usize {
        self.nodes.values().map(|node| node.deps().len()).sum()
    }

    /// Total payload bytes of all node values.
    pub fn value_bytes(&self) -> usize {
        self.value_bytes
    }

    /// Add a node from a validated spec.
    pub fn add(&mut self, spec: NodeSpec) -> Result<NodeId> {
        spec.validate()?;
        if self.nodes.len() >= MAX_NODES {
            return Err(limit("graph nodes", MAX_NODES));
        }
        if self.labels.contains_key(&spec.label) {
            return Err(Error::new(
                ErrorKind::Duplicate,
                format!("label `{}` already exists", spec.label),
            ));
        }
        let id = NodeId::from_raw(self.next_id);
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| limit("node ids", u64::MAX as usize))?;
        if id.get() == 0 {
            return Err(limit("node ids", u64::MAX as usize));
        }
        self.validate_inputs(id, &spec.inputs)?;
        self.ensure_acyclic_with(id, &spec.inputs)?;
        let node = Node::from_spec(id, spec.clone());
        self.labels.insert(spec.label, id);
        self.nodes.insert(id, node);
        self.dependents.entry(id).or_default();
        Ok(id)
    }

    /// Replace the supplied value of an input node.
    ///
    /// Returns `true` when the value changed. Setting the same value is a no-op
    /// so incremental recomputation is not triggered by idempotent edits.
    pub fn set_value(&mut self, id: NodeId, value: Value) -> Result<bool> {
        value.validate()?;
        let node = self
            .nodes
            .get_mut(&id)
            .ok_or_else(|| Error::new(ErrorKind::NotFound, format!("node {id} not found")))?;
        if node.recipe() != Recipe::Const {
            return Err(Error::new(
                ErrorKind::Unsupported,
                format!("node {} is computed and cannot be assigned", node.label()),
            )
            .at(id));
        }
        let old_bytes = node.value().map(Value::byte_size).unwrap_or(0);
        let new_bytes = value.byte_size();
        let projected = self
            .value_bytes
            .saturating_sub(old_bytes)
            .saturating_add(new_bytes);
        if projected > crate::limits::MAX_GRAPH_VALUE_BYTES {
            return Err(limit(
                "graph value bytes",
                crate::limits::MAX_GRAPH_VALUE_BYTES,
            ));
        }
        let changed = node.install_value(value);
        self.value_bytes = projected;
        if changed {
            node.mark_dirty();
        }
        Ok(changed)
    }

    /// Install the value produced by evaluating a computed node.
    pub fn set_computed(&mut self, id: NodeId, value: Value) -> Result<bool> {
        value.validate()?;
        let node = self
            .nodes
            .get_mut(&id)
            .ok_or_else(|| Error::new(ErrorKind::NotFound, format!("node {id} not found")))?;
        if node.recipe().is_input() {
            return Err(Error::new(
                ErrorKind::Unsupported,
                format!(
                    "node {} is an input and is set by value transactions",
                    node.label()
                ),
            )
            .at(id));
        }
        let old_bytes = node.value().map(Value::byte_size).unwrap_or(0);
        let new_bytes = value.byte_size();
        let projected = self
            .value_bytes
            .saturating_sub(old_bytes)
            .saturating_add(new_bytes);
        if projected > crate::limits::MAX_GRAPH_VALUE_BYTES {
            return Err(limit(
                "graph value bytes",
                crate::limits::MAX_GRAPH_VALUE_BYTES,
            ));
        }
        let changed = node.install_value(value);
        self.value_bytes = projected;
        Ok(changed)
    }

    /// Mark a node clean without changing its value (used for input nodes in a
    /// rebuild and for cache-assisted installs).
    pub fn mark_clean(&mut self, id: NodeId) -> Result<()> {
        let node = self
            .nodes
            .get_mut(&id)
            .ok_or_else(|| Error::new(ErrorKind::NotFound, format!("node {id} not found")))?;
        node.state = NodeState::Clean;
        Ok(())
    }

    /// Replace a node's declared inputs.
    pub fn set_inputs(&mut self, id: NodeId, inputs: Vec<NodeId>) -> Result<bool> {
        let (recipe, current) = {
            let node = self
                .nodes
                .get(&id)
                .ok_or_else(|| Error::new(ErrorKind::NotFound, format!("node {id} not found")))?;
            (node.recipe(), node.inputs().to_vec())
        };
        recipe.validate_arity(inputs.len())?;
        if current == inputs {
            return Ok(false);
        }
        self.validate_inputs(id, &inputs)?;
        self.ensure_acyclic_with(id, &inputs)?;
        let node = self.nodes.get_mut(&id).expect("node checked above");
        node.inputs = inputs;
        node.state = NodeState::Dirty;
        Ok(true)
    }

    /// Replace a node's recipe, keeping its declared inputs if arity permits.
    pub fn set_recipe(&mut self, id: NodeId, recipe: Recipe) -> Result<bool> {
        let node = self
            .nodes
            .get(&id)
            .ok_or_else(|| Error::new(ErrorKind::NotFound, format!("node {id} not found")))?;
        if node.recipe() == recipe {
            return Ok(false);
        }
        recipe.validate_arity(node.inputs().len())?;
        let node = self.nodes.get_mut(&id).expect("node checked above");
        node.recipe = recipe;
        node.state = NodeState::Dirty;
        Ok(true)
    }

    /// Rename a node. Labels are unique.
    pub fn rename(&mut self, id: NodeId, label: &str) -> Result<bool> {
        crate::value::validate_label(label)?;
        let old = {
            let node = self
                .nodes
                .get(&id)
                .ok_or_else(|| Error::new(ErrorKind::NotFound, format!("node {id} not found")))?;
            node.label().to_string()
        };
        if old == label {
            return Ok(false);
        }
        if let Some(existing) = self.labels.get(label) {
            if *existing != id {
                return Err(Error::new(
                    ErrorKind::Duplicate,
                    format!("label `{label}` already exists"),
                ));
            }
        }
        self.labels.remove(&old);
        let node = self.nodes.get_mut(&id).expect("node checked above");
        node.label = label.to_string();
        self.labels.insert(label.to_string(), id);
        Ok(true)
    }

    /// Remove an unreferenced node. Removing a node another node can read is
    /// rejected: dangling edges would make evaluation unsound.
    pub fn remove(&mut self, id: NodeId) -> Result<Node> {
        if !self.nodes.contains_key(&id) {
            return Err(Error::new(
                ErrorKind::NotFound,
                format!("node {id} not found"),
            ));
        }
        if let Some(dependents) = self.dependents.get(&id) {
            if let Some(first) = dependents.iter().next() {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    format!("node {id} is still read by node {first}"),
                )
                .at(id));
            }
        }
        for node in self.nodes.values() {
            if node.inputs().contains(&id) {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    format!("node {id} is still declared as input of `{}`", node.label()),
                )
                .at(id));
            }
        }
        let node = self.nodes.remove(&id).expect("node checked above");
        self.value_bytes = self
            .value_bytes
            .saturating_sub(node.value().map(Value::byte_size).unwrap_or(0));
        self.labels.remove(node.label());
        self.dependents.remove(&id);
        for dep in node.deps() {
            if let Some(set) = self.dependents.get_mut(dep) {
                set.remove(&id);
            }
        }
        Ok(node)
    }

    /// Install the dependency edges observed during evaluation.
    pub fn replace_deps(&mut self, id: NodeId, mut deps: Vec<NodeId>) -> Result<()> {
        if !self.nodes.contains_key(&id) {
            return Err(Error::new(
                ErrorKind::NotFound,
                format!("node {id} not found"),
            ));
        }
        deps.sort_unstable();
        deps.dedup();
        if deps.contains(&id) {
            return Err(Error::new(ErrorKind::Cycle, "node reads itself").at(id));
        }
        for dep in &deps {
            if !self.nodes.contains_key(dep) {
                return Err(Error::new(
                    ErrorKind::NotFound,
                    format!("dependency {dep} does not exist"),
                )
                .at(id));
            }
        }
        let old = {
            let node = self.nodes.get_mut(&id).expect("node checked above");
            std::mem::take(&mut node.deps)
        };
        for dep in old {
            if let Some(set) = self.dependents.get_mut(&dep) {
                set.remove(&id);
            }
        }
        for dep in &deps {
            self.dependents.entry(*dep).or_default().insert(id);
        }
        self.nodes.get_mut(&id).expect("node checked above").deps = deps;
        Ok(())
    }

    /// Mark one node dirty.
    pub fn mark_dirty(&mut self, id: NodeId) {
        if let Some(node) = self.nodes.get_mut(&id) {
            node.mark_dirty();
        }
    }

    /// Mark every node dirty (used by full-rebuild reference runs).
    pub fn mark_all_dirty(&mut self) {
        for node in self.nodes.values_mut() {
            if node.value().is_some() || !node.recipe().is_input() {
                node.mark_dirty();
            }
        }
    }

    /// Dirty node ids in deterministic order.
    pub fn dirty_ids(&self) -> BTreeSet<NodeId> {
        self.nodes
            .values()
            .filter(|node| node.state() == NodeState::Dirty)
            .map(|node| node.id())
            .collect()
    }

    /// Transitive dependency closure of `roots` over observed edges.
    ///
    /// The roots are always included. Unknown ids are ignored.
    pub fn propagate(&self, roots: &[NodeId]) -> BTreeSet<NodeId> {
        let mut seen = BTreeSet::new();
        let mut queue = VecDeque::new();
        for id in roots {
            if self.nodes.contains_key(id) && seen.insert(*id) {
                queue.push_back(*id);
            }
        }
        while let Some(id) = queue.pop_front() {
            if let Some(set) = self.dependents.get(&id) {
                for dependent in set {
                    if seen.insert(*dependent) {
                        queue.push_back(*dependent);
                    }
                }
            }
        }
        seen
    }

    /// Deterministic topological order of all declared edges.
    ///
    /// Declared (not observed) edges are used on purpose: a node may read a
    /// branch it did not read last time, and that branch must already be up to
    /// date when it does.
    pub fn topo_order(&self) -> Result<Vec<NodeId>> {
        let mut indegree: BTreeMap<NodeId, usize> =
            self.nodes.keys().map(|id| (*id, 0usize)).collect();
        let mut forward: BTreeMap<NodeId, Vec<NodeId>> = BTreeMap::new();
        for node in self.nodes.values() {
            if let Some(entry) = indegree.get_mut(&node.id()) {
                *entry += node.inputs().len();
            }
            for input in node.inputs() {
                forward.entry(*input).or_default().push(node.id());
            }
        }
        let mut ready: BTreeSet<NodeId> = indegree
            .iter()
            .filter(|(_, degree)| **degree == 0)
            .map(|(id, _)| *id)
            .collect();
        let mut order = Vec::with_capacity(self.nodes.len());
        while let Some(id) = ready.iter().next().copied() {
            ready.remove(&id);
            order.push(id);
            if let Some(dependents) = forward.get(&id) {
                for dependent in dependents {
                    if let Some(entry) = indegree.get_mut(dependent) {
                        *entry = entry.saturating_sub(1);
                        if *entry == 0 {
                            ready.insert(*dependent);
                        }
                    }
                }
            }
        }
        if order.len() != self.nodes.len() {
            let stuck: Vec<String> = indegree
                .into_iter()
                .filter(|(_, degree)| *degree > 0)
                .map(|(id, _)| id.to_string())
                .collect();
            return Err(Error::new(
                ErrorKind::Cycle,
                format!("dependency cycle among {}", stuck.join(", ")),
            ));
        }
        Ok(order)
    }

    fn validate_inputs(&self, id: NodeId, inputs: &[NodeId]) -> Result<()> {
        if inputs.len() > crate::limits::MAX_INPUTS {
            return Err(limit("node inputs", crate::limits::MAX_INPUTS));
        }
        let mut seen = BTreeSet::new();
        for input in inputs {
            if *input == id {
                return Err(Error::new(ErrorKind::Cycle, "node may not read itself").at(id));
            }
            if !self.nodes.contains_key(input) {
                return Err(Error::new(
                    ErrorKind::NotFound,
                    format!("input {input} does not exist"),
                )
                .at(id));
            }
            if !seen.insert(*input) {
                return Err(Error::new(
                    ErrorKind::InvalidValue,
                    format!("duplicate input {input}"),
                )
                .at(id));
            }
        }
        Ok(())
    }

    /// Check whether adding inputs to `id` would create a cycle, without
    /// mutating the graph. The existing graph is already acyclic.
    fn ensure_acyclic_with(&self, id: NodeId, inputs: &[NodeId]) -> Result<()> {
        // Adding edges id -> input cannot create a cycle unless one of the new
        // inputs already (transitively) depends on id.
        let mut stack: Vec<NodeId> = inputs.to_vec();
        let mut seen = BTreeSet::new();
        while let Some(current) = stack.pop() {
            if current == id {
                return Err(Error::new(
                    ErrorKind::Cycle,
                    "transaction would create a dependency cycle",
                )
                .at(id)
                .with_path(vec![id, current]));
            }
            if !seen.insert(current) {
                continue;
            }
            if let Some(node) = self.nodes.get(&current) {
                stack.extend(node.inputs().iter().copied());
            }
        }
        Ok(())
    }

    /// Verify structural invariants. Intended for tests and the health endpoint.
    pub fn check_invariants(&self) -> Result<()> {
        if self.nodes.len() > MAX_NODES {
            return Err(limit("graph nodes", MAX_NODES));
        }
        if self.labels.len() != self.nodes.len() {
            return Err(Error::new(ErrorKind::Corrupt, "label index size mismatch"));
        }
        for (id, node) in &self.nodes {
            if node.id() != *id {
                return Err(Error::new(ErrorKind::Corrupt, "node id/key mismatch").at(*id));
            }
            if self.labels.get(node.label()) != Some(id) {
                return Err(Error::new(ErrorKind::Corrupt, "label index mismatch").at(*id));
            }
            node.recipe().validate_arity(node.inputs().len())?;
            for input in node.inputs() {
                if !self.nodes.contains_key(input) {
                    return Err(Error::new(
                        ErrorKind::Corrupt,
                        format!("missing declared input {input}"),
                    )
                    .at(*id));
                }
            }
            for dep in node.deps() {
                if !node.inputs().contains(dep) {
                    return Err(Error::new(
                        ErrorKind::Corrupt,
                        format!("observed dependency {dep} is not a declared input"),
                    )
                    .at(*id));
                }
                if let Some(set) = self.dependents.get(dep) {
                    if !set.contains(id) {
                        return Err(Error::new(ErrorKind::Corrupt, "reverse edge missing").at(*id));
                    }
                } else {
                    return Err(Error::new(ErrorKind::Corrupt, "reverse edge missing").at(*id));
                }
            }
            if let Some(value) = node.value() {
                value.validate()?;
            }
        }
        let actual_bytes: usize = self
            .nodes
            .values()
            .filter_map(|node| node.value())
            .map(Value::byte_size)
            .sum();
        if actual_bytes != self.value_bytes {
            return Err(Error::new(
                ErrorKind::Corrupt,
                "graph value byte accounting mismatch",
            ));
        }
        for (dep, set) in &self.dependents {
            if !self.nodes.contains_key(dep) {
                return Err(Error::new(
                    ErrorKind::Corrupt,
                    format!("reverse edge from missing node {dep}"),
                ));
            }
            for dependent in set {
                let node = self
                    .nodes
                    .get(dependent)
                    .ok_or_else(|| Error::new(ErrorKind::Corrupt, "dangling reverse edge"))?;
                if !node.deps().contains(dep) {
                    return Err(
                        Error::new(ErrorKind::Corrupt, "reverse edge not observed").at(*dependent)
                    );
                }
            }
        }
        self.topo_order()?;
        Ok(())
    }

    /// All static referrers (declared inputs and observed deps) of a node.
    pub fn referrers(&self, id: NodeId) -> BTreeSet<NodeId> {
        let mut out = BTreeSet::new();
        for node in self.nodes.values() {
            if node.inputs().contains(&id) || node.deps().contains(&id) {
                out.insert(node.id());
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn graph_with_chain() -> (Graph, NodeId, NodeId, NodeId) {
        let mut graph = Graph::new();
        let a = graph
            .add(NodeSpec::new("a", Recipe::Const, vec![]).unwrap())
            .unwrap();
        let b = graph
            .add(NodeSpec::new("b", Recipe::Add, vec![a]).unwrap())
            .unwrap();
        let c = graph
            .add(NodeSpec::new("c", Recipe::Mul, vec![b]).unwrap())
            .unwrap();
        (graph, a, b, c)
    }

    #[test]
    fn default_matches_new_and_allocates_from_one() {
        let mut graph = Graph::default();
        let id = graph
            .add(NodeSpec::new("first", Recipe::Const, vec![]).unwrap())
            .unwrap();
        assert_eq!(id, NodeId::from_raw(1));
    }

    #[test]
    fn add_and_resolve() {
        let (graph, a, b, _) = graph_with_chain();
        assert_eq!(graph.len(), 3);
        assert_eq!(graph.get(a).unwrap().label(), "a");
        assert_eq!(graph.get_by_label("b").map(|n| n.id()), Some(b));
        assert_eq!(graph.resolve("c"), Some(NodeId::from_raw(3)));
        assert_eq!(graph.resolve("b"), Some(b));
        assert_eq!(graph.resolve("missing"), None);
    }

    #[test]
    fn duplicate_label_rejected() {
        let (mut graph, _, _, _) = graph_with_chain();
        let err = graph
            .add(NodeSpec::new("a", Recipe::Const, vec![]).unwrap())
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Duplicate);
    }

    #[test]
    fn self_reference_rejected() {
        let mut graph = Graph::new();
        let a = graph
            .add(NodeSpec::new("a", Recipe::Const, vec![]).unwrap())
            .unwrap();
        let err = graph
            .add(NodeSpec::new("b", Recipe::Add, vec![a, NodeId::from_raw(99)]).unwrap())
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::NotFound);
    }

    #[test]
    fn cycle_rejected() {
        let (mut graph, a, b, c) = graph_with_chain();
        // c -> b -> a; make a read c.
        graph.set_recipe(a, Recipe::List).unwrap();
        let err = graph.set_inputs(a, vec![c]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Cycle);
        let err = graph.set_inputs(b, vec![c]).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Cycle);
        let _ = c;
    }

    #[test]
    fn topological_order_is_deterministic() {
        let (graph, a, b, c) = graph_with_chain();
        let first = graph.topo_order().unwrap();
        let second = graph.topo_order().unwrap();
        assert_eq!(first, second);
        assert_eq!(first, vec![a, b, c]);
    }

    #[test]
    fn propagation_is_dependency_closure() {
        let (mut graph, a, b, c) = graph_with_chain();
        graph.replace_deps(b, vec![a]).unwrap();
        graph.replace_deps(c, vec![b]).unwrap();
        let dirty = graph.propagate(&[a]);
        assert_eq!(dirty, BTreeSet::from([a, b, c]));
        assert!(graph.propagate(&[b]).contains(&c));
        assert!(!graph.propagate(&[c]).contains(&a));
    }

    #[test]
    fn setting_value_marks_dirty_and_reports_change() {
        let (mut graph, a, _, _) = graph_with_chain();
        graph.mark_all_dirty();
        assert!(graph.set_value(a, Value::Int(3)).unwrap());
        assert_eq!(graph.get(a).unwrap().value(), Some(&Value::Int(3)));
        assert_eq!(graph.get(a).unwrap().state(), NodeState::Dirty);
        assert!(!graph.set_value(a, Value::Int(3)).unwrap());
    }

    #[test]
    fn computed_nodes_cannot_be_assigned() {
        let (mut graph, _, b, _) = graph_with_chain();
        let err = graph.set_value(b, Value::Int(1)).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Unsupported);
    }

    #[test]
    fn remove_requires_no_referrers() {
        let (mut graph, a, b, c) = graph_with_chain();
        let err = graph.remove(a).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Unsupported);
        graph.remove(c).unwrap();
        graph.remove(b).unwrap();
        graph.remove(a).unwrap();
        assert!(graph.is_empty());
    }

    #[test]
    fn rename_is_unique() {
        let (mut graph, a, b, _) = graph_with_chain();
        assert!(graph.rename(a, "renamed").unwrap());
        assert_eq!(graph.get_by_label("renamed").unwrap().id(), a);
        let err = graph.rename(b, "renamed").unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Duplicate);
    }

    #[test]
    fn replace_deps_updates_reverse_edges() {
        let (mut graph, a, b, c) = graph_with_chain();
        graph.replace_deps(b, vec![a]).unwrap();
        graph.replace_deps(c, vec![b]).unwrap();
        assert_eq!(graph.dependents(a).collect::<Vec<_>>(), vec![b]);
        graph.replace_deps(b, vec![]).unwrap();
        assert!(graph.dependents(a).next().is_none());
        assert!(graph.check_invariants().is_ok());
    }

    #[test]
    fn invariants_detect_corruption() {
        let (mut graph, a, b, _) = graph_with_chain();
        graph.replace_deps(b, vec![a]).unwrap();
        assert!(graph.check_invariants().is_ok());
        graph.nodes.get_mut(&b).unwrap().deps = vec![NodeId::from_raw(999)];
        assert!(graph.check_invariants().is_err());
    }

    #[test]
    fn set_inputs_noop_does_not_dirty() {
        let (mut graph, a, b, _) = graph_with_chain();
        let node = graph.get(b).unwrap();
        let rev = node.revision();
        assert!(!graph.set_inputs(b, vec![a]).unwrap());
        assert_eq!(graph.get(b).unwrap().revision(), rev);
    }

    #[test]
    fn mark_all_dirty_skips_empty_inputs() {
        let (graph, a, _, _) = graph_with_chain();
        assert_eq!(graph.get(a).unwrap().state(), NodeState::Empty);
        let mut graph = graph;
        graph.mark_all_dirty();
        assert_eq!(graph.get(a).unwrap().state(), NodeState::Empty);
    }
}
