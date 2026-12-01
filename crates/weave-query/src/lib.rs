//! Weave queries: incremental aggregations and bounded change observers.

#![forbid(unsafe_code)]

pub mod observe;
pub mod query;

pub use observe::{ChangeEvent, ObserverHub, ObserverStats};
pub use query::{LiveQuery, QueryKind, QuerySet, QueryUpdate};
