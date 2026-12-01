//! Weave scheduler: deterministic planning, cycle guards and evaluation.

#![forbid(unsafe_code)]

pub mod cycle;
pub mod dirty;
pub mod engine;
pub mod executor;

pub use cycle::{check_acyclic, find_cycle, graph_edges};
pub use dirty::{plan, plan_all, DirtyPlan};
pub use engine::{CommitKind, CommitReport, CommitSummary, Engine, EngineStats, NodeChange};
pub use executor::{evaluate, plan_reads, ReadPlan};
