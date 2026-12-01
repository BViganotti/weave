//! Smoke tests for the fuzz harness itself. The full campaigns are CLI-driven.

use weave_fuzz::{codec_target, graph_target, hex_preview, json_target, rng::Rng, FuzzStats};

#[test]
fn rng_is_deterministic_and_bounded() {
    let mut first = Rng::new(7);
    let mut second = Rng::new(7);
    for _ in 0..100 {
        assert_eq!(first.next_u64(), second.next_u64());
    }
    for _ in 0..1000 {
        assert!(first.below(7) < 7);
    }
    assert_ne!(Rng::new(1).next_u64(), Rng::new(2).next_u64());
}

#[test]
fn hex_preview_is_bounded() {
    assert_eq!(hex_preview(&[0, 1, 255], 10), "0001ff");
    assert_eq!(hex_preview(&[0, 1, 255, 2], 2), "0001…");
}

#[test]
fn small_target_runs_never_report_panics() {
    for (name, stats) in [
        ("json", json_target::run(50, 11)),
        ("codec", codec_target::run(50, 12)),
        ("graph", graph_target::run(50, 13)),
    ] {
        assert_eq!(stats.cases, 50, "{name}");
        assert_eq!(stats.panics, 0, "{name}");
        assert!(stats.checks >= 50, "{name}");
    }
}

#[test]
fn stats_merge_is_saturating_in_practice() {
    let mut stats = FuzzStats::default();
    stats.merge(FuzzStats {
        cases: 2,
        rejected: 1,
        accepted: 1,
        checks: 2,
        panics: 0,
    });
    stats.merge(FuzzStats {
        cases: 3,
        rejected: 2,
        accepted: 1,
        checks: 3,
        panics: 0,
    });
    assert_eq!(stats.cases, 5);
    assert_eq!(stats.rejected, 3);
    assert_eq!(stats.accepted, 2);
}
