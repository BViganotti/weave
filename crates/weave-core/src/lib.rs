//! Weave core: typed values, graph nodes and transactional graph mutation.
//!
//! The crate is deliberately dependency-free. It does not know how to compute
//! recipes (that is the scheduler's job), how to persist values (cache) or how
//! to render a graph (studio). It owns the invariants those layers rely on.

#![forbid(unsafe_code)]

pub mod codec;
pub mod error;
pub mod graph;
pub mod limits;
pub mod node;
pub mod transaction;
pub mod value;

pub use error::{Error, ErrorKind, Result};
pub use graph::Graph;
pub use limits::*;
pub use node::{Node, NodeId, NodeSpec, NodeState, ReadStrategy, Recipe};
pub use transaction::{NodeRef, Transaction, TxChanges, TxOp};
pub use value::Value;

/// Semantic version of the core data model.
pub const CORE_VERSION: &str = env!("CARGO_PKG_VERSION");
