//! Shared helpers for the headless examples.

#![forbid(unsafe_code)]

use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

/// A unique directory under the platform temporary directory. The caller owns
/// cleanup. Used only by examples and benchmarks.
pub fn unique_temp_dir(tag: &str) -> PathBuf {
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let path = std::env::temp_dir().join(format!(
        "weave-example-{tag}-{}-{stamp}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&path);
    let _ = std::fs::create_dir_all(&path);
    path
}

/// Print a section divider so the examples read well in a terminal.
pub fn section(title: &str) {
    println!(
        "\n── {title} {}",
        "─".repeat(58usize.saturating_sub(title.len()))
    );
}
