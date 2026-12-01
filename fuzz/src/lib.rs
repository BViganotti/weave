//! Deterministic fuzzing harness. No external crates, no coverage library.

#![forbid(unsafe_code)]

pub mod codec_target;
pub mod graph_target;
pub mod json_target;
pub mod rng;

/// Aggregate counts from one target run.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FuzzStats {
    /// Cases executed.
    pub cases: u64,
    /// Cases that were rejected by a parser/validator.
    pub rejected: u64,
    /// Cases that were accepted and further checked.
    pub accepted: u64,
    /// Duplicate checks that passed.
    pub checks: u64,
    /// Panics caught (must remain zero).
    pub panics: u64,
}

impl FuzzStats {
    /// Merge another run.
    pub fn merge(&mut self, other: FuzzStats) {
        self.cases = self.cases.saturating_add(other.cases);
        self.rejected = self.rejected.saturating_add(other.rejected);
        self.accepted = self.accepted.saturating_add(other.accepted);
        self.checks = self.checks.saturating_add(other.checks);
        self.panics = self.panics.saturating_add(other.panics);
    }
}

/// Hex prefix used in failure reports. Long payloads are truncated.
pub fn hex_preview(bytes: &[u8], max: usize) -> String {
    let shown = bytes.len().min(max);
    let mut text = String::with_capacity(shown * 2);
    for byte in &bytes[..shown] {
        text.push_str(&format!("{byte:02x}"));
    }
    if bytes.len() > shown {
        text.push('…');
    }
    text
}
