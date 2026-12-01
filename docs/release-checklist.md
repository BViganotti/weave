# Release checklist

No CI is used. This is the manual gate before tagging or pushing a release.

## Code

- [ ] `cargo fmt --all -- --check`
- [ ] `RUSTFLAGS="-D warnings" cargo clippy --workspace --all-targets -- -D warnings`
- [ ] `cargo test`
- [ ] `cargo test --release`
- [ ] `RUSTFLAGS="-D warnings" cargo build --release`
- [ ] No new external dependencies (`cargo tree` shows workspace paths only)
- [ ] No `unsafe` introduced
- [ ] No `.github/workflows`

## Acceptance

- [ ] `cargo test -p weave-tests` (1,000 DAGs, malformed corpus, cache)
- [ ] `cargo run --release -p weave-fuzz -- --iterations 20000`
- [ ] `cargo run --release -p weave-bench -- --write`
- [ ] `tests/browser/run.sh`
- [ ] `make coverage` and record the summary
- [ ] `FINAL_REPORT.md` updated with current LOC, commit count, test totals,
      coverage and benchmark run
- [ ] `LIMITATIONS.md` reviewed for any new gaps

## Product flow

- [ ] Studio launches, browser opens, token URL works
- [ ] Dashboard edit changes only the dependent closure
- [ ] Cache badge appears after returning to an earlier value
- [ ] Graph shows observed vs latent edges and the closure
- [ ] Query add/remove works and recompute counts move only when gated
- [ ] Audit rebuild reports zero value changes
- [ ] Scenario switch resets graph/queries/observers and keeps cache
- [ ] No console errors in the browser

## Repository

- [ ] `git status` clean
- [ ] README, LICENSE, CHANGELOG, docs, LIMITATIONS, FINAL_REPORT present
- [ ] `PUSH.md` only if no remote or push failed
- [ ] Tag `v0.1.0` if this is the first release
- [ ] Push the branch and tag (public origin per the project prompt)

## Notes

The cache is disposable; a release may bump `CACHE_FORMAT_VERSION` without a
migration. The trace hash must remain cache- and timing-independent. Update the
format docs if keys, entry bytes or version change.
