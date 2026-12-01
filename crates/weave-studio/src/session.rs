//! Studio state: the demo engine, live queries, observers and cache.
//!
//! The HTTP layer is a thin adapter over this type. Tests exercise the same
//! session API without opening a socket.

use crate::demo::{self, Demo, DEFAULT_SCENARIO};
use std::env;
use std::path::PathBuf;
use std::time::{Duration, Instant};
use weave_cache::{CacheConfig, Hash, VerifyReport};
use weave_core::error::{Error, ErrorKind, Result};
use weave_core::{NodeId, Transaction};
use weave_query::{ChangeEvent, ObserverHub, QueryKind, QuerySet};
use weave_sched::{CommitReport, Engine};

/// Studio initialization.
#[derive(Clone, Debug)]
pub struct StudioConfig {
    /// Cache configuration, or `None` for no content cache.
    pub cache: Option<CacheConfig>,
}

impl Default for StudioConfig {
    fn default() -> Self {
        StudioConfig {
            cache: Some(CacheConfig::persistent(default_cache_dir())),
        }
    }
}

impl StudioConfig {
    /// Memory-only Studio, useful for tests.
    pub fn memory() -> Self {
        StudioConfig {
            cache: Some(CacheConfig::memory()),
        }
    }

    /// Disable the content cache entirely.
    pub fn no_cache() -> Self {
        StudioConfig { cache: None }
    }
}

/// Resolve the default persistent cache directory for this platform.
pub fn default_cache_dir() -> PathBuf {
    if let Ok(dir) = env::var("WEAVE_CACHE_DIR") {
        if !dir.trim().is_empty() {
            return PathBuf::from(dir);
        }
    }
    #[cfg(target_os = "macos")]
    {
        if let Some(home) = env::var_os("HOME") {
            return PathBuf::from(home)
                .join("Library")
                .join("Application Support")
                .join("weave")
                .join("cache");
        }
    }
    #[cfg(target_os = "windows")]
    {
        if let Some(local) = env::var_os("LOCALAPPDATA") {
            return PathBuf::from(local).join("weave").join("cache");
        }
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        if let Some(cache) = env::var_os("XDG_CACHE_HOME") {
            return PathBuf::from(cache).join("weave");
        }
        if let Some(home) = env::var_os("HOME") {
            return PathBuf::from(home).join(".cache").join("weave");
        }
    }
    env::temp_dir().join("weave-cache")
}

/// The live Studio session.
pub struct Studio {
    engine: Engine,
    queries: QuerySet,
    hub: ObserverHub,
    demo: Demo,
    cache_notice: Option<String>,
    started: Instant,
}

impl Studio {
    /// Build a Studio with the default scenario.
    pub fn new(config: StudioConfig) -> Result<Self> {
        let (graph, demo) = demo::build(DEFAULT_SCENARIO)?;
        let mut cache_notice = None;
        let engine = match &config.cache {
            None => Engine::from_graph(graph)?,
            Some(cache_config) => {
                match Engine::from_graph_with_cache(graph.clone(), cache_config.clone()) {
                    Ok(engine) => engine,
                    Err(error) => {
                        cache_notice = Some(format!(
                            "persistent cache unavailable ({error}); using memory cache"
                        ));
                        Engine::from_graph_with_cache(graph, CacheConfig::memory())?
                    }
                }
            }
        };
        Self::assemble(engine, demo, cache_notice)
    }

    fn assemble(mut engine: Engine, demo: Demo, cache_notice: Option<String>) -> Result<Self> {
        engine.rebuild()?;
        let mut queries = QuerySet::new();
        install_queries(&mut queries, &demo, &engine)?;
        Ok(Studio {
            engine,
            queries,
            hub: ObserverHub::new(),
            demo,
            cache_notice,
            started: Instant::now(),
        })
    }

    /// Engine access.
    pub fn engine(&self) -> &Engine {
        &self.engine
    }

    /// Live query set.
    pub fn queries(&self) -> &QuerySet {
        &self.queries
    }

    /// Current scenario metadata.
    pub fn demo(&self) -> &Demo {
        &self.demo
    }

    /// Non-fatal cache warning.
    pub fn cache_notice(&self) -> Option<&str> {
        self.cache_notice.as_deref()
    }

    /// Uptime in milliseconds.
    pub fn uptime_ms(&self) -> u64 {
        self.started.elapsed().as_millis().min(u128::from(u64::MAX)) as u64
    }

    /// Apply a transaction, update queries and notify observers.
    pub fn commit(&mut self, transaction: &Transaction) -> Result<CommitReport> {
        let report = self.engine.commit(transaction)?;
        self.after_report(&report);
        Ok(report)
    }

    /// Full audit rebuild.
    pub fn rebuild(&mut self) -> Result<CommitReport> {
        let report = self.engine.rebuild()?;
        if !report.changes.is_empty() {
            self.after_report(&report);
        }
        Ok(report)
    }

    fn after_report(&mut self, report: &CommitReport) {
        self.hub.notify(report);
        let changed: std::collections::BTreeSet<NodeId> =
            report.changes.iter().map(|change| change.node).collect();
        if !changed.is_empty() {
            self.queries
                .refresh(&changed, self.engine.graph(), report.seq);
        }
    }

    /// Replace the scenario, preserving the content cache.
    pub fn reset(&mut self, scenario: &str) -> Result<()> {
        let (graph, demo) = demo::build(scenario)?;
        for query in &demo.queries {
            for label in &query.inputs {
                if graph.get_by_label(label).is_none() {
                    return Err(Error::new(
                        ErrorKind::Corrupt,
                        format!("scenario `{scenario}` query references missing `{label}`"),
                    ));
                }
            }
        }
        self.engine.reset(graph)?;
        self.engine.rebuild()?;
        let mut queries = QuerySet::new();
        install_queries(&mut queries, &demo, &self.engine)?;
        self.queries = queries;
        self.hub = ObserverHub::new();
        self.demo = demo;
        Ok(())
    }

    /// Add a live query over resolved node ids.
    pub fn add_query(&mut self, name: &str, kind: QueryKind, inputs: Vec<NodeId>) -> Result<u64> {
        self.queries.add(
            name,
            kind,
            inputs,
            self.engine.graph(),
            self.engine.generation(),
        )
    }

    /// Remove a live query.
    pub fn remove_query(&mut self, id: u64) -> Result<()> {
        self.queries.remove(id).map(|_| ())
    }

    /// Subscribe to engine changes for SSE.
    pub fn subscribe_events(&mut self) -> Result<u64> {
        self.hub.subscribe(None)
    }

    /// Drain queued events for one SSE client.
    pub fn drain_events(&mut self, id: u64, max: usize) -> Result<Vec<ChangeEvent>> {
        self.hub.drain(id, max)
    }

    /// Remove an event subscription.
    pub fn unsubscribe_events(&mut self, id: u64) -> Result<()> {
        self.hub.unsubscribe(id)
    }

    /// Verify cache integrity.
    pub fn verify_cache(&mut self) -> Option<VerifyReport> {
        self.engine.verify_cache()
    }

    /// Clear the cache.
    pub fn clear_cache(&mut self) -> Option<usize> {
        self.engine.clear_cache()
    }

    /// Remove one cache entry by its hex key.
    pub fn remove_cache_entry(&mut self, key: &str) -> Result<bool> {
        let key = Hash::parse_hex(key).ok_or_else(|| {
            Error::new(
                ErrorKind::InvalidValue,
                "cache key must be exactly 64 hex characters",
            )
        })?;
        self.engine
            .remove_cache_entry(key)
            .ok_or_else(|| Error::new(ErrorKind::Unsupported, "cache is disabled"))
    }

    /// Time since start, used by tests only.
    pub fn elapsed(&self) -> Duration {
        self.started.elapsed()
    }
}

fn install_queries(queries: &mut QuerySet, demo: &Demo, engine: &Engine) -> Result<()> {
    for query in &demo.queries {
        let mut inputs = Vec::with_capacity(query.inputs.len());
        for label in &query.inputs {
            let node = engine.graph().get_by_label(label).ok_or_else(|| {
                Error::new(
                    ErrorKind::Corrupt,
                    format!(
                        "scenario query `{}` references missing `{label}`",
                        query.name
                    ),
                )
            })?;
            inputs.push(node.id());
        }
        queries.add(
            &query.name,
            query.kind,
            inputs,
            engine.graph(),
            engine.generation(),
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use weave_core::{TxOp, Value};

    fn int(value: &Value) -> Option<i64> {
        match value {
            Value::Int(value) => Some(*value),
            _ => None,
        }
    }

    fn text(value: &Value) -> Option<&str> {
        match value {
            Value::Str(value) => Some(value),
            _ => None,
        }
    }

    fn studio() -> Studio {
        Studio::new(StudioConfig::memory()).unwrap()
    }

    #[test]
    fn default_scenario_is_evaluated() {
        let studio = studio();
        let graph = studio.engine().graph();
        assert_eq!(
            graph.get_by_label("Row 1").unwrap().value().and_then(int),
            Some(16)
        );
        assert_eq!(
            graph.get_by_label("Grand").unwrap().value().and_then(int),
            Some(43)
        );
        assert_eq!(
            graph.get_by_label("Status").unwrap().value().and_then(text),
            Some("HIGH")
        );
        assert_eq!(studio.demo().id, "spreadsheet");
        assert_eq!(studio.queries().len(), 3);
        assert!(studio.engine().graph().check_invariants().is_ok());
    }

    #[test]
    fn editing_input_updates_dependents_and_queries() {
        let mut studio = studio();
        let tx = Transaction::from_ops(vec![TxOp::set_value("A1", Value::Int(20))]).unwrap();
        let report = studio.commit(&tx).unwrap();
        assert!(report
            .dirty
            .contains(&studio.engine().graph().get_by_label("Row 1").unwrap().id()));
        assert!(!report
            .dirty
            .contains(&studio.engine().graph().get_by_label("Row 2").unwrap().id()));
        assert_eq!(
            studio
                .engine()
                .graph()
                .get_by_label("Grand")
                .unwrap()
                .value()
                .and_then(int),
            Some(51)
        );
        let query = studio
            .queries()
            .list()
            .into_iter()
            .find(|query| query.name() == "Input sum")
            .unwrap();
        assert_eq!(query.value().and_then(int), Some(51));
    }

    #[test]
    fn graph_is_unchanged_after_failed_edit() {
        let mut studio = studio();
        let before = studio
            .engine()
            .graph()
            .get_by_label("Grand")
            .unwrap()
            .value()
            .cloned();
        let tx =
            Transaction::from_ops(vec![TxOp::set_value("A1", Value::Str("nope".into()))]).unwrap();
        assert!(studio.commit(&tx).is_err());
        assert_eq!(
            studio
                .engine()
                .graph()
                .get_by_label("Grand")
                .unwrap()
                .value()
                .cloned(),
            before
        );
    }

    #[test]
    fn scenario_reset_rebuilds() {
        let mut studio = studio();
        studio.reset("metrics").unwrap();
        assert_eq!(studio.demo().id, "metrics");
        assert!(studio.engine().graph().get_by_label("Status").is_some());
        assert!(studio.engine().graph().get_by_label("A1").is_none());
        studio.reset("spreadsheet").unwrap();
        assert!(studio.engine().graph().get_by_label("A1").is_some());
        assert!(studio.reset("missing").is_err());
    }

    #[test]
    fn observers_receive_events() {
        let mut studio = studio();
        let watcher = studio.subscribe_events().unwrap();
        let tx = Transaction::from_ops(vec![TxOp::set_value("B1", Value::Int(5))]).unwrap();
        studio.commit(&tx).unwrap();
        let events = studio.drain_events(watcher, 100).unwrap();
        assert!(!events.is_empty());
        assert!(events
            .iter()
            .any(|event| event.label == "Row 1" && event.new == Some(Value::Int(17))));
        studio.unsubscribe_events(watcher).unwrap();
    }

    #[test]
    fn add_and_remove_query() {
        let mut studio = studio();
        let a1 = studio.engine().graph().get_by_label("A1").unwrap().id();
        let id = studio
            .add_query("Just A1", QueryKind::Sum, vec![a1])
            .unwrap();
        assert!(studio
            .add_query("Just A1", QueryKind::Sum, vec![a1])
            .is_err());
        studio.remove_query(id).unwrap();
        assert!(studio.remove_query(id).is_err());
    }

    #[test]
    fn cache_is_used_and_can_be_verified() {
        let mut studio = studio();
        let stats = studio.engine().cache_stats().unwrap();
        assert!(stats.puts >= 1);
        let report = studio.rebuild().unwrap();
        assert!(!report.cache_hits.is_empty());
        let verify = studio.verify_cache().unwrap();
        assert_eq!(verify.corrupt, 0);
        assert!(studio.clear_cache().unwrap() >= 1);
        assert_eq!(studio.engine().cache_stats().unwrap().entries, 0);
    }

    #[test]
    fn individual_cache_entries_can_be_removed() {
        let mut studio = studio();
        let entries = studio.engine().cache_entries().unwrap();
        assert!(!entries.is_empty());
        let key = entries[0].key.to_hex();
        assert!(studio.remove_cache_entry(&key).unwrap());
        assert!(!studio.remove_cache_entry(&key).unwrap());
        assert_eq!(
            studio.engine().cache_entries().unwrap().len(),
            entries.len() - 1
        );
        assert!(studio.remove_cache_entry("not-hex").is_err());
    }

    #[test]
    fn dynamic_branch_status_flips() {
        let mut studio = studio();
        let tx =
            Transaction::from_ops(vec![TxOp::set_value("High threshold", Value::Float(100.0))])
                .unwrap();
        let report = studio.commit(&tx).unwrap();
        let pick = studio.engine().graph().get_by_label("Pick").unwrap();
        assert_eq!(pick.value().and_then(int), Some(43));
        assert_eq!(
            studio
                .engine()
                .graph()
                .get_by_label("Status")
                .unwrap()
                .value()
                .and_then(text),
            Some("LOW")
        );
        assert!(report
            .dirty
            .contains(&studio.engine().graph().get_by_label("Pick").unwrap().id()));
    }
}
