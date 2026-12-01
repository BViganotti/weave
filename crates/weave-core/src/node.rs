//! Nodes and recipes.
//!
//! A node has a label, a pure recipe, a bounded ordered list of declared inputs
//! and the dependency edges observed during its last successful evaluation.
//! Declared inputs are the only nodes a recipe may read; observed deps are the
//! subset it actually read. Invalidation follows observed deps, which is what
//! makes `select`, `and` and `or` dynamically dependent.

use crate::error::{limit, Error, ErrorKind, Result};
use crate::limits::MAX_INPUTS;
use crate::value::{validate_label, Value};
use std::fmt;

/// Stable identity of a node inside one graph. Ids are never reused.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct NodeId(u64);

impl NodeId {
    /// Construct an id from a raw integer (used by persistence and the API).
    pub const fn from_raw(raw: u64) -> Self {
        NodeId(raw)
    }

    /// Raw integer representation.
    pub const fn get(self) -> u64 {
        self.0
    }
}

impl fmt::Display for NodeId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "n{}", self.0)
    }
}

/// The pure operation a node performs.
///
/// Recipes are data, not closures: this keeps them hashable, portable across
/// sessions and impossible to make side effects from. `Const` nodes are inputs
/// whose value is set by transactions.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Recipe {
    /// Input node; value is supplied through a transaction.
    Const,
    Add,
    Sub,
    Mul,
    Div,
    Rem,
    Neg,
    Abs,
    Min,
    Max,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
    And,
    Or,
    Not,
    Concat,
    Len,
    Slice,
    Upper,
    Lower,
    List,
    Index,
    Sum,
    Count,
    Any,
    All,
    Select,
    Clamp,
}

/// How a recipe chooses which declared inputs to read.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadStrategy {
    /// Reads every declared input.
    All,
    /// Reads no declared inputs.
    None,
    /// Reads `[cond]` plus one of the remaining inputs.
    Select,
    /// Short-circuits on the first input.
    And,
    /// Short-circuits on the first input.
    Or,
    /// Reads inputs 0 and 1 and ignores the rest (slice, index, clamp).
    Fixed(usize),
}

impl Recipe {
    /// Stable lowercase recipe name.
    pub fn name(self) -> &'static str {
        match self {
            Recipe::Const => "const",
            Recipe::Add => "add",
            Recipe::Sub => "sub",
            Recipe::Mul => "mul",
            Recipe::Div => "div",
            Recipe::Rem => "rem",
            Recipe::Neg => "neg",
            Recipe::Abs => "abs",
            Recipe::Min => "min",
            Recipe::Max => "max",
            Recipe::Eq => "eq",
            Recipe::Ne => "ne",
            Recipe::Lt => "lt",
            Recipe::Le => "le",
            Recipe::Gt => "gt",
            Recipe::Ge => "ge",
            Recipe::And => "and",
            Recipe::Or => "or",
            Recipe::Not => "not",
            Recipe::Concat => "concat",
            Recipe::Len => "len",
            Recipe::Slice => "slice",
            Recipe::Upper => "upper",
            Recipe::Lower => "lower",
            Recipe::List => "list",
            Recipe::Index => "index",
            Recipe::Sum => "sum",
            Recipe::Count => "count",
            Recipe::Any => "any",
            Recipe::All => "all",
            Recipe::Select => "select",
            Recipe::Clamp => "clamp",
        }
    }

    /// Parse a recipe name (case-insensitive, trimmed).
    pub fn parse(name: &str) -> Option<Self> {
        let normalized = name.trim().to_ascii_lowercase();
        let all = [
            Recipe::Const,
            Recipe::Add,
            Recipe::Sub,
            Recipe::Mul,
            Recipe::Div,
            Recipe::Rem,
            Recipe::Neg,
            Recipe::Abs,
            Recipe::Min,
            Recipe::Max,
            Recipe::Eq,
            Recipe::Ne,
            Recipe::Lt,
            Recipe::Le,
            Recipe::Gt,
            Recipe::Ge,
            Recipe::And,
            Recipe::Or,
            Recipe::Not,
            Recipe::Concat,
            Recipe::Len,
            Recipe::Slice,
            Recipe::Upper,
            Recipe::Lower,
            Recipe::List,
            Recipe::Index,
            Recipe::Sum,
            Recipe::Count,
            Recipe::Any,
            Recipe::All,
            Recipe::Select,
            Recipe::Clamp,
        ];
        all.into_iter().find(|recipe| recipe.name() == normalized)
    }

    /// Minimum number of declared inputs.
    pub fn min_inputs(self) -> usize {
        match self {
            Recipe::Const | Recipe::List => 0,
            Recipe::Add
            | Recipe::Sub
            | Recipe::Mul
            | Recipe::Min
            | Recipe::Max
            | Recipe::Concat
            | Recipe::Sum
            | Recipe::Count
            | Recipe::Any
            | Recipe::All => 1,
            Recipe::Div
            | Recipe::Rem
            | Recipe::Eq
            | Recipe::Ne
            | Recipe::Lt
            | Recipe::Le
            | Recipe::Gt
            | Recipe::Ge
            | Recipe::And
            | Recipe::Or
            | Recipe::Index => 2,
            Recipe::Neg
            | Recipe::Abs
            | Recipe::Not
            | Recipe::Len
            | Recipe::Upper
            | Recipe::Lower => 1,
            Recipe::Slice | Recipe::Select | Recipe::Clamp => 3,
        }
    }

    /// Maximum number of declared inputs.
    pub fn max_inputs(self) -> usize {
        match self {
            Recipe::Const => 0,
            Recipe::Neg
            | Recipe::Abs
            | Recipe::Not
            | Recipe::Len
            | Recipe::Upper
            | Recipe::Lower => 1,
            Recipe::Div
            | Recipe::Rem
            | Recipe::Eq
            | Recipe::Ne
            | Recipe::Lt
            | Recipe::Le
            | Recipe::Gt
            | Recipe::Ge
            | Recipe::And
            | Recipe::Or
            | Recipe::Index => 2,
            Recipe::Slice | Recipe::Select | Recipe::Clamp => 3,
            Recipe::Add
            | Recipe::Sub
            | Recipe::Mul
            | Recipe::Min
            | Recipe::Max
            | Recipe::Concat
            | Recipe::List
            | Recipe::Sum
            | Recipe::Count
            | Recipe::Any
            | Recipe::All => MAX_INPUTS,
        }
    }

    /// Which inputs the recipe may read.
    pub fn read_strategy(self) -> ReadStrategy {
        match self {
            Recipe::Const => ReadStrategy::None,
            Recipe::Select => ReadStrategy::Select,
            Recipe::And => ReadStrategy::And,
            Recipe::Or => ReadStrategy::Or,
            Recipe::Slice | Recipe::Index | Recipe::Clamp => ReadStrategy::Fixed(2),
            _ => ReadStrategy::All,
        }
    }

    /// True when the node's value is supplied externally rather than computed.
    pub fn is_input(self) -> bool {
        matches!(self, Recipe::Const)
    }

    /// Validate arity for a declared input count.
    pub fn validate_arity(self, count: usize) -> Result<()> {
        if count > MAX_INPUTS {
            return Err(limit("node inputs", MAX_INPUTS));
        }
        if count < self.min_inputs() {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                format!(
                    "recipe `{}` requires at least {} input(s), got {}",
                    self.name(),
                    self.min_inputs(),
                    count
                ),
            ));
        }
        if count > self.max_inputs() {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                format!(
                    "recipe `{}` accepts at most {} input(s), got {}",
                    self.name(),
                    self.max_inputs(),
                    count
                ),
            ));
        }
        Ok(())
    }
}

/// Evaluation state of a node.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NodeState {
    /// An input node that has not received a value yet.
    Empty,
    /// Needs evaluation before it can be read.
    Dirty,
    /// Last evaluation succeeded and no observed dependency changed.
    Clean,
    /// A previous evaluation failed (only visible inside a failed audit).
    Failed,
}

impl NodeState {
    /// Stable lowercase name.
    pub fn as_str(self) -> &'static str {
        match self {
            NodeState::Empty => "empty",
            NodeState::Dirty => "dirty",
            NodeState::Clean => "clean",
            NodeState::Failed => "failed",
        }
    }
}

/// Parameters used to create a node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeSpec {
    /// Unique human-readable label.
    pub label: String,
    /// Pure operation.
    pub recipe: Recipe,
    /// Declared inputs, in argument order.
    pub inputs: Vec<NodeId>,
}

impl NodeSpec {
    /// Build and validate a node spec.
    pub fn new(label: impl Into<String>, recipe: Recipe, inputs: Vec<NodeId>) -> Result<Self> {
        let spec = NodeSpec {
            label: label.into(),
            recipe,
            inputs,
        };
        spec.validate()?;
        Ok(spec)
    }

    /// Validate label and arity without consulting the graph.
    pub fn validate(&self) -> Result<()> {
        validate_label(&self.label)?;
        self.recipe.validate_arity(self.inputs.len())
    }
}

/// A node in a graph.
#[derive(Clone, Debug)]
pub struct Node {
    pub(crate) id: NodeId,
    pub(crate) label: String,
    pub(crate) recipe: Recipe,
    pub(crate) inputs: Vec<NodeId>,
    pub(crate) deps: Vec<NodeId>,
    pub(crate) value: Option<Value>,
    pub(crate) revision: u64,
    pub(crate) state: NodeState,
    pub(crate) error: Option<String>,
    pub(crate) evaluations: u64,
}

impl Node {
    pub(crate) fn from_spec(id: NodeId, spec: NodeSpec) -> Self {
        let state = if spec.recipe.is_input() {
            NodeState::Empty
        } else {
            NodeState::Dirty
        };
        Node {
            id,
            label: spec.label,
            recipe: spec.recipe,
            inputs: spec.inputs,
            deps: Vec::new(),
            value: None,
            revision: 0,
            state,
            error: None,
            evaluations: 0,
        }
    }

    /// Stable node id.
    pub fn id(&self) -> NodeId {
        self.id
    }

    /// Human-readable unique label.
    pub fn label(&self) -> &str {
        &self.label
    }

    /// The node's recipe.
    pub fn recipe(&self) -> Recipe {
        self.recipe
    }

    /// Declared input ids in argument order.
    pub fn inputs(&self) -> &[NodeId] {
        &self.inputs
    }

    /// Observed dependencies from the last successful evaluation.
    pub fn deps(&self) -> &[NodeId] {
        &self.deps
    }

    /// Current value, if known.
    pub fn value(&self) -> Option<&Value> {
        self.value.as_ref()
    }

    /// Value revision; increments only when the value actually changes.
    pub fn revision(&self) -> u64 {
        self.revision
    }

    /// Current node state.
    pub fn state(&self) -> NodeState {
        self.state
    }

    /// Last error text, if the node was left failed.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Number of successful evaluations.
    pub fn evaluations(&self) -> u64 {
        self.evaluations
    }

    pub(crate) fn install_value(&mut self, value: Value) -> bool {
        let changed = self.value.as_ref() != Some(&value);
        if changed {
            self.value = Some(value);
            self.revision = self.revision.wrapping_add(1);
        }
        self.state = NodeState::Clean;
        self.error = None;
        self.evaluations = self.evaluations.saturating_add(1);
        changed
    }

    pub(crate) fn install_deps(&mut self, deps: Vec<NodeId>) {
        self.deps = deps;
    }

    pub(crate) fn mark_dirty(&mut self) {
        if self.state != NodeState::Dirty {
            self.state = NodeState::Dirty;
        }
    }

    pub(crate) fn fail(&mut self, message: String) {
        self.state = NodeState::Failed;
        self.error = Some(if message.len() > 1024 {
            message[..1024].to_string()
        } else {
            message
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recipe_names_roundtrip() {
        let recipes = [
            Recipe::Const,
            Recipe::Add,
            Recipe::Select,
            Recipe::Clamp,
            Recipe::Sum,
        ];
        for recipe in recipes {
            assert_eq!(Recipe::parse(recipe.name()), Some(recipe));
        }
    }

    #[test]
    fn parse_is_case_insensitive() {
        assert_eq!(Recipe::parse(" SeLeCt "), Some(Recipe::Select));
        assert_eq!(Recipe::parse("nope"), None);
    }

    #[test]
    fn arity_is_checked() {
        assert!(Recipe::Select.validate_arity(3).is_ok());
        assert!(Recipe::Select.validate_arity(2).is_err());
        assert!(Recipe::Const.validate_arity(1).is_err());
        assert!(Recipe::Add.validate_arity(MAX_INPUTS + 1).is_err());
    }

    #[test]
    fn ids_render_with_prefix() {
        assert_eq!(NodeId::from_raw(12).to_string(), "n12");
    }

    #[test]
    fn node_starts_dirty_or_empty() {
        let spec = NodeSpec::new("a", Recipe::Const, vec![]).unwrap();
        let node = Node::from_spec(NodeId::from_raw(1), spec);
        assert_eq!(node.state(), NodeState::Empty);

        let spec = NodeSpec::new("b", Recipe::Add, vec![]).unwrap_err();
        assert_eq!(spec.kind(), ErrorKind::InvalidValue);
    }

    #[test]
    fn value_revision_only_moves_on_change() {
        let spec = NodeSpec::new("a", Recipe::Const, vec![]).unwrap();
        let mut node = Node::from_spec(NodeId::from_raw(1), spec);
        assert!(node.install_value(Value::Int(1)));
        assert_eq!(node.revision(), 1);
        assert!(!node.install_value(Value::Int(1)));
        assert_eq!(node.revision(), 1);
        assert!(node.install_value(Value::Int(2)));
        assert_eq!(node.revision(), 2);
    }

    #[test]
    fn read_strategy_matches_dynamic_recipes() {
        assert_eq!(Recipe::Select.read_strategy(), ReadStrategy::Select);
        assert_eq!(Recipe::And.read_strategy(), ReadStrategy::And);
        assert_eq!(Recipe::Const.read_strategy(), ReadStrategy::None);
        assert_eq!(Recipe::Add.read_strategy(), ReadStrategy::All);
    }
}
