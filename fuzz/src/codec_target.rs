//! Fuzz target (implementation follows).

#![forbid(unsafe_code)]

use crate::FuzzStats;

/// Run this deterministic target.
pub fn run(_iterations: u64, _seed: u64) -> FuzzStats {
    FuzzStats::default()
}
