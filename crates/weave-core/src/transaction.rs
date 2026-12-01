//! Atomic transactions.
//!
//! A transaction is an ordered list of graph edits plus an intent. The whole
//! list is applied to a staging copy and only installed if every edit validates.
//! Evaluation is not part of the core transaction; the scheduler stages the
//! same way and adds evaluation failure to the rollback boundary.

use crate::error::{limit, Error, ErrorKind, Result};
use crate::graph::Graph;
use crate::limits::{MAX_LABEL_LEN, MAX_TX_OPS};
use crate::node::{NodeId, Recipe};
use crate::value::Value;
use std::collections::BTreeSet;

/// A reference to a node by stable id or unique label.
///
/// Labels are resolved when the operation is applied, so one transaction can
/// add a node and refer to it by label in a later operation.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeRef {
    /// Stable numeric id.
    Id(NodeId),
    /// Unique label.
    Label(String),
}

impl NodeRef {
    /// Reference by label.
    pub fn label(label: impl Into<String>) -> Self {
        NodeRef::Label(label.into())
    }

    /// Reference by id.
    pub fn id(id: NodeId) -> Self {
        NodeRef::Id(id)
    }

    /// Resolve against a graph.
    pub fn resolve(&self, graph: &Graph) -> Result<NodeId> {
        match self {
            NodeRef::Id(id) => {
                if graph.get(*id).is_some() {
                    Ok(*id)
                } else {
                    Err(Error::new(
                        ErrorKind::NotFound,
                        format!("node {id} not found"),
                    ))
                }
            }
            NodeRef::Label(label) => {
                if label.len() > MAX_LABEL_LEN {
                    return Err(limit("label bytes", MAX_LABEL_LEN));
                }
                graph
                    .get_by_label(label)
                    .map(|node| node.id())
                    .ok_or_else(|| {
                        Error::new(ErrorKind::NotFound, format!("label `{label}` not found"))
                    })
            }
        }
    }
}

impl From<NodeId> for NodeRef {
    fn from(value: NodeId) -> Self {
        NodeRef::Id(value)
    }
}

impl From<&str> for NodeRef {
    fn from(value: &str) -> Self {
        NodeRef::Label(value.to_string())
    }
}

/// One graph edit.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TxOp {
    /// Add a node. Inputs may reference labels created earlier in this tx.
    Add {
        /// Unique label for the new node.
        label: String,
        /// Pure recipe.
        recipe: Recipe,
        /// Declared inputs.
        inputs: Vec<NodeRef>,
    },
    /// Set the value of a `const` node.
    SetValue {
        /// Target node.
        node: NodeRef,
        /// New typed value.
        value: Value,
    },
    /// Replace a node's declared inputs.
    SetInputs {
        /// Target node.
        node: NodeRef,
        /// New declared inputs.
        inputs: Vec<NodeRef>,
    },
    /// Replace a node's recipe. Input arity must still be valid.
    SetRecipe {
        /// Target node.
        node: NodeRef,
        /// New recipe.
        recipe: Recipe,
    },
    /// Rename a node.
    Rename {
        /// Target node.
        node: NodeRef,
        /// New unique label.
        label: String,
    },
    /// Remove an unreferenced node.
    Remove {
        /// Target node.
        node: NodeRef,
    },
}

impl TxOp {
    /// `set_value(label, value)` convenience.
    pub fn set_value(node: impl Into<NodeRef>, value: Value) -> Self {
        TxOp::SetValue {
            node: node.into(),
            value,
        }
    }

    /// `add(label, recipe, inputs)` convenience.
    pub fn add(label: impl Into<String>, recipe: Recipe, inputs: Vec<NodeRef>) -> Self {
        TxOp::Add {
            label: label.into(),
            recipe,
            inputs,
        }
    }
}

/// Everything the scheduler needs to know about a structurally applied tx.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TxChanges {
    /// Nodes created, in creation order.
    pub added: Vec<NodeId>,
    /// Nodes removed, in removal order.
    pub removed: Vec<NodeId>,
    /// Nodes whose value was explicitly assigned.
    pub values: Vec<NodeId>,
    /// Nodes whose structural definition changed.
    pub structural: Vec<NodeId>,
    /// Nodes renamed (no recomputation required).
    pub renamed: Vec<NodeId>,
}

impl TxChanges {
    /// Dirty roots: added, assigned and structurally changed nodes.
    pub fn roots(&self) -> Vec<NodeId> {
        let mut set = BTreeSet::new();
        set.extend(self.added.iter().copied());
        set.extend(self.values.iter().copied());
        set.extend(self.structural.iter().copied());
        set.into_iter().collect()
    }

    /// True when nothing changed.
    pub fn is_empty(&self) -> bool {
        self.added.is_empty()
            && self.removed.is_empty()
            && self.values.is_empty()
            && self.structural.is_empty()
            && self.renamed.is_empty()
    }
}

/// A bounded, ordered list of graph edits.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Transaction {
    ops: Vec<TxOp>,
}

impl Transaction {
    /// An empty transaction.
    pub fn new() -> Self {
        Transaction { ops: Vec::new() }
    }

    /// Build from operations, enforcing the op limit.
    pub fn from_ops(ops: Vec<TxOp>) -> Result<Self> {
        if ops.len() > MAX_TX_OPS {
            return Err(limit("transaction operations", MAX_TX_OPS));
        }
        Ok(Transaction { ops })
    }

    /// Append an operation. Fails when the limit is reached.
    pub fn push(&mut self, op: TxOp) -> Result<()> {
        if self.ops.len() >= MAX_TX_OPS {
            return Err(limit("transaction operations", MAX_TX_OPS));
        }
        self.ops.push(op);
        Ok(())
    }

    /// Builder form of [`Transaction::push`].
    pub fn with(mut self, op: TxOp) -> Result<Self> {
        self.push(op)?;
        Ok(self)
    }

    /// Number of operations.
    pub fn len(&self) -> usize {
        self.ops.len()
    }

    /// True when there are no operations.
    pub fn is_empty(&self) -> bool {
        self.ops.is_empty()
    }

    /// Read-only operations.
    pub fn ops(&self) -> &[TxOp] {
        &self.ops
    }

    /// Apply to a staging graph.
    ///
    /// This mutates `graph` as it goes. Callers that need atomicity must pass a
    /// clone, as [`Graph::apply_transaction`] and the scheduler do. The method
    /// is public so the scheduler does not need to clone twice.
    pub fn apply_staged(&self, graph: &mut Graph) -> Result<TxChanges> {
        if self.ops.len() > MAX_TX_OPS {
            return Err(limit("transaction operations", MAX_TX_OPS));
        }
        let mut changes = TxChanges::default();
        for (index, op) in self.ops.iter().enumerate() {
            self.apply_one(op, graph, &mut changes)
                .map_err(|error| error.context(&format!("operation {}", index + 1)))?;
        }
        changes.added.sort_unstable();
        changes.removed.sort_unstable();
        changes.values.sort_unstable();
        changes.values.dedup();
        changes.structural.sort_unstable();
        changes.structural.dedup();
        changes.renamed.sort_unstable();
        changes.renamed.dedup();
        Ok(changes)
    }

    fn apply_one(&self, op: &TxOp, graph: &mut Graph, changes: &mut TxChanges) -> Result<()> {
        match op {
            TxOp::Add {
                label,
                recipe,
                inputs,
            } => {
                let mut resolved = Vec::with_capacity(inputs.len());
                for input in inputs {
                    resolved.push(input.resolve(graph)?);
                }
                let spec = crate::node::NodeSpec::new(label.clone(), *recipe, resolved)?;
                let id = graph.add(spec)?;
                changes.added.push(id);
            }
            TxOp::SetValue { node, value } => {
                let id = node.resolve(graph)?;
                if graph.set_value(id, value.clone())? {
                    changes.values.push(id);
                }
            }
            TxOp::SetInputs { node, inputs } => {
                let id = node.resolve(graph)?;
                let mut resolved = Vec::with_capacity(inputs.len());
                for input in inputs {
                    resolved.push(input.resolve(graph)?);
                }
                if graph.set_inputs(id, resolved)? {
                    changes.structural.push(id);
                }
            }
            TxOp::SetRecipe { node, recipe } => {
                let id = node.resolve(graph)?;
                if graph.set_recipe(id, *recipe)? {
                    changes.structural.push(id);
                }
            }
            TxOp::Rename { node, label } => {
                let id = node.resolve(graph)?;
                if graph.rename(id, label)? {
                    changes.renamed.push(id);
                }
            }
            TxOp::Remove { node } => {
                let id = node.resolve(graph)?;
                graph.remove(id)?;
                changes.removed.push(id);
                changes.added.retain(|added| *added != id);
            }
        }
        Ok(())
    }
}

impl Graph {
    /// Apply a transaction atomically at the structural level.
    ///
    /// Evaluation errors are handled by the scheduler, which calls
    /// [`Transaction::apply_staged`] on its own clone.
    pub fn apply_transaction(&mut self, transaction: &Transaction) -> Result<TxChanges> {
        let mut staged = self.clone();
        let changes = transaction.apply_staged(&mut staged)?;
        staged.check_invariants()?;
        *self = staged;
        Ok(changes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::graph::Graph;
    use crate::node::NodeSpec;

    #[test]
    fn applies_operations_in_order() {
        let mut graph = Graph::new();
        let tx = Transaction::from_ops(vec![
            TxOp::add("a", Recipe::Const, vec![]),
            TxOp::set_value("a", Value::Int(4)),
            TxOp::add("b", Recipe::Add, vec![NodeRef::label("a")]),
        ])
        .unwrap();
        let changes = graph.apply_transaction(&tx).unwrap();
        assert_eq!(changes.added.len(), 2);
        assert_eq!(changes.values.len(), 1);
        assert_eq!(
            graph.get_by_label("a").unwrap().value(),
            Some(&Value::Int(4))
        );
        assert_eq!(graph.get_by_label("b").unwrap().inputs().len(), 1);
    }

    #[test]
    fn operation_failure_rolls_back_everything() {
        let mut graph = Graph::new();
        let a = graph
            .add(NodeSpec::new("a", Recipe::Const, vec![]).unwrap())
            .unwrap();
        let before = graph.clone();
        let tx = Transaction::from_ops(vec![
            TxOp::set_value(a, Value::Int(9)),
            TxOp::add("b", Recipe::Add, vec![NodeRef::id(NodeId::from_raw(999))]),
        ])
        .unwrap();
        let err = graph.apply_transaction(&tx).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::NotFound);
        assert_eq!(graph.len(), before.len());
        assert_eq!(graph.get(a).unwrap().value(), None);
    }

    #[test]
    fn cycles_are_rejected_atomically() {
        let mut graph = Graph::new();
        let a = graph
            .add(NodeSpec::new("a", Recipe::Const, vec![]).unwrap())
            .unwrap();
        let b = graph
            .add(NodeSpec::new("b", Recipe::Add, vec![a]).unwrap())
            .unwrap();
        let tx = Transaction::from_ops(vec![
            TxOp::SetRecipe {
                node: NodeRef::id(a),
                recipe: Recipe::List,
            },
            TxOp::SetInputs {
                node: NodeRef::id(a),
                inputs: vec![NodeRef::id(b)],
            },
        ])
        .unwrap();
        let err = graph.apply_transaction(&tx).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Cycle);
        assert!(graph.apply_transaction(&Transaction::new()).is_ok());
    }

    #[test]
    fn transaction_op_limit_is_enforced() {
        let ops = (0..=MAX_TX_OPS)
            .map(|i| TxOp::add(format!("n{i}"), Recipe::Const, vec![]))
            .collect();
        let err = Transaction::from_ops(ops).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Limit);

        let mut tx = Transaction::new();
        for i in 0..MAX_TX_OPS {
            tx.push(TxOp::add(format!("n{i}"), Recipe::Const, vec![]))
                .unwrap();
        }
        let err = tx
            .push(TxOp::add("overflow", Recipe::Const, vec![]))
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Limit);
    }

    #[test]
    fn resolve_prefers_ids_and_falls_back_to_labels() {
        let mut graph = Graph::new();
        let a = graph
            .add(NodeSpec::new("42", Recipe::Const, vec![]).unwrap())
            .unwrap();
        // Label "42" exists but there is no node id 42; label lookup wins.
        assert_eq!(NodeRef::label("42").resolve(&graph).unwrap(), a);
        assert_eq!(NodeRef::id(a).resolve(&graph).unwrap(), a);
        assert!(NodeRef::id(NodeId::from_raw(42)).resolve(&graph).is_err());
    }

    #[test]
    fn set_inputs_and_recipe_are_reported() {
        let mut graph = Graph::new();
        let a = graph
            .add(NodeSpec::new("a", Recipe::Const, vec![]).unwrap())
            .unwrap();
        let b = graph
            .add(NodeSpec::new("b", Recipe::Abs, vec![a]).unwrap())
            .unwrap();
        let tx = Transaction::from_ops(vec![TxOp::SetRecipe {
            node: NodeRef::id(b),
            recipe: Recipe::Neg,
        }])
        .unwrap();
        let changes = graph.apply_transaction(&tx).unwrap();
        assert_eq!(changes.structural, vec![b]);
        assert!(changes.roots().contains(&b));
    }

    #[test]
    fn empty_ops_are_noop() {
        let mut graph = Graph::new();
        let changes = graph.apply_transaction(&Transaction::new()).unwrap();
        assert!(changes.is_empty());
        assert!(changes.roots().is_empty());
    }

    #[test]
    fn remove_reports_node() {
        let mut graph = Graph::new();
        let a = graph
            .add(NodeSpec::new("a", Recipe::Const, vec![]).unwrap())
            .unwrap();
        let tx = Transaction::from_ops(vec![TxOp::Remove {
            node: NodeRef::id(a),
        }])
        .unwrap();
        let changes = graph.apply_transaction(&tx).unwrap();
        assert_eq!(changes.removed, vec![a]);
        assert!(graph.is_empty());
    }
}
