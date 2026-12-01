//! The Weave engine: atomic commits, minimal recomputation, optional cache and
//! deterministic evaluation traces.
//!
//! A commit is staged on a clone of the graph. Values are evaluated in declared
//! topological order over the observed-dependency closure. Any validation or
//! evaluation error restores the complete previous graph. Cache entries are
//! content-addressed, so entries written during a failed commit remain sound.

use crate::cycle;
use crate::dirty::{self, DirtyPlan};
use crate::executor;
use std::collections::{BTreeSet, VecDeque};
use std::time::Instant;
use weave_cache::{
    key_for, sha256, Cache, CacheConfig, CacheEntryInfo, CacheStats, Hash, Hasher, Lookup,
    VerifyReport,
};
use weave_core::codec::encode_value;
use weave_core::error::{Error, ErrorKind, Result};
use weave_core::limits::MAX_REPORT_HISTORY;
use weave_core::transaction::{NodeRef, Transaction, TxChanges, TxOp};
use weave_core::{Graph, NodeId, Value};

/// Whether a report came from a transaction or a full audit rebuild.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CommitKind {
    /// A graph transaction.
    Commit,
    /// A full-graph audit evaluation.
    Rebuild,
}

impl CommitKind {
    /// Stable lowercase name.
    pub fn as_str(self) -> &'static str {
        match self {
            CommitKind::Commit => "commit",
            CommitKind::Rebuild => "rebuild",
        }
    }
}

/// A value that changed (or a node that was added or removed).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeChange {
    /// Node id.
    pub node: NodeId,
    /// Label at the end of the commit (or before removal).
    pub label: String,
    /// Previous value.
    pub old: Option<Value>,
    /// New value.
    pub new: Option<Value>,
    /// Previous revision.
    pub old_revision: u64,
    /// New revision.
    pub new_revision: u64,
}

/// Full report for one commit or rebuild.
#[derive(Clone, Debug)]
pub struct CommitReport {
    /// Monotonic event number.
    pub seq: u64,
    /// Commit or audit rebuild.
    pub kind: CommitKind,
    /// Number of transaction operations.
    pub ops: usize,
    /// Added node ids.
    pub added: Vec<NodeId>,
    /// Removed node ids.
    pub removed: Vec<NodeId>,
    /// Renamed node ids.
    pub renamed: Vec<NodeId>,
    /// Dirty roots.
    pub roots: Vec<NodeId>,
    /// Affected closure, including input roots.
    pub dirty: Vec<NodeId>,
    /// Affected nodes in evaluation order.
    pub order: Vec<NodeId>,
    /// Computed nodes actually evaluated (cache misses).
    pub recomputed: Vec<NodeId>,
    /// Computed nodes served by the cache.
    pub cache_hits: Vec<NodeId>,
    /// Computed nodes evaluated to the same value as before.
    pub unchanged: Vec<NodeId>,
    /// Value changes, ordered by node id.
    pub changes: Vec<NodeChange>,
    /// Deterministic trace hash (excludes timing and cache classification).
    pub trace: Hash,
    /// Wall-clock duration for display only.
    pub elapsed_micros: u64,
    /// Whether a cache was active.
    pub cache_enabled: bool,
}

impl CommitReport {
    /// Number of values that actually changed.
    pub fn changed_count(&self) -> usize {
        self.changes.len()
    }

    /// Number of computed nodes visited (evaluated or cached).
    pub fn touched_count(&self) -> usize {
        self.recomputed.len() + self.cache_hits.len()
    }
}

/// Compact history entry; does not retain values.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CommitSummary {
    /// Event number.
    pub seq: u64,
    /// Commit or rebuild.
    pub kind: CommitKind,
    /// Number of transaction operations.
    pub ops: usize,
    /// Added nodes.
    pub added: usize,
    /// Removed nodes.
    pub removed: usize,
    /// Affected nodes.
    pub dirty: usize,
    /// Computed nodes evaluated.
    pub recomputed: usize,
    /// Computed nodes served from cache.
    pub cache_hits: usize,
    /// Values changed.
    pub changed: usize,
    /// Deterministic trace hash.
    pub trace: Hash,
    /// Duration for display only.
    pub elapsed_micros: u64,
}

/// Cumulative engine counters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct EngineStats {
    /// Successful commits.
    pub commits: u64,
    /// Successful rebuilds.
    pub rebuilds: u64,
    /// Failed commits or rebuilds (rolled back).
    pub failures: u64,
    /// Transaction operations applied.
    pub tx_ops: u64,
    /// Computed nodes evaluated (cache misses).
    pub node_evaluations: u64,
    /// Computed nodes served by cache.
    pub cache_hits: u64,
    /// Values changed.
    pub changed_nodes: u64,
}

/// The incremental engine.
pub struct Engine {
    graph: Graph,
    cache: Option<Cache>,
    generation: u64,
    stats: EngineStats,
    last_report: Option<CommitReport>,
    history: VecDeque<CommitSummary>,
}

impl Default for Engine {
    fn default() -> Self {
        Engine::new()
    }
}

impl Engine {
    /// Engine with an empty graph and no cache.
    pub fn new() -> Self {
        Engine {
            graph: Graph::new(),
            cache: None,
            generation: 0,
            stats: EngineStats::default(),
            last_report: None,
            history: VecDeque::new(),
        }
    }

    /// Engine with an empty graph and an opened cache.
    pub fn with_cache(config: CacheConfig) -> Result<Self> {
        Ok(Engine {
            cache: Some(Cache::open(config)?),
            ..Engine::new()
        })
    }

    /// Engine over an existing graph, no cache. Invariants are verified.
    pub fn from_graph(graph: Graph) -> Result<Self> {
        graph.check_invariants()?;
        Ok(Engine {
            graph,
            ..Engine::new()
        })
    }

    /// Engine over an existing graph with a cache.
    pub fn from_graph_with_cache(graph: Graph, config: CacheConfig) -> Result<Self> {
        graph.check_invariants()?;
        let cache = Cache::open(config)?;
        Ok(Engine {
            graph,
            cache: Some(cache),
            generation: 0,
            stats: EngineStats::default(),
            last_report: None,
            history: VecDeque::new(),
        })
    }

    /// Replace the graph, preserving the cache and resetting sequence/stats.
    pub fn reset(&mut self, graph: Graph) -> Result<()> {
        graph.check_invariants()?;
        self.graph = graph;
        self.generation = 0;
        self.stats = EngineStats::default();
        self.last_report = None;
        self.history.clear();
        Ok(())
    }

    /// Read-only graph.
    pub fn graph(&self) -> &Graph {
        &self.graph
    }

    /// Last successful report.
    pub fn last_report(&self) -> Option<&CommitReport> {
        self.last_report.as_ref()
    }

    /// Bounded history of compact reports.
    pub fn history(&self) -> &VecDeque<CommitSummary> {
        &self.history
    }

    /// Cumulative stats.
    pub fn stats(&self) -> EngineStats {
        self.stats
    }

    /// Monotonic event number of the last successful operation.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    /// Cache counters when a cache is active.
    pub fn cache_stats(&self) -> Option<CacheStats> {
        self.cache.as_ref().map(Cache::stats)
    }

    /// True when the active cache is backed by a directory.
    pub fn cache_is_persistent(&self) -> bool {
        self.cache
            .as_ref()
            .map(Cache::is_persistent)
            .unwrap_or(false)
    }

    /// Cache ledger when a cache is active.
    pub fn cache_entries(&self) -> Option<Vec<CacheEntryInfo>> {
        self.cache.as_ref().map(Cache::entries)
    }

    /// Verify cache integrity, removing corrupt entries.
    pub fn verify_cache(&mut self) -> Option<VerifyReport> {
        self.cache.as_mut().map(Cache::verify_all)
    }

    /// Clear cache entries, returning how many were removed.
    pub fn clear_cache(&mut self) -> Option<usize> {
        self.cache.as_mut().map(Cache::clear)
    }

    /// Remove one cache entry by content key. Returns `None` when caching is
    /// disabled and `Some(false)` when the key was not present.
    pub fn remove_cache_entry(&mut self, key: Hash) -> Option<bool> {
        self.cache.as_mut().map(|cache| cache.remove(key))
    }

    /// Commit a transaction atomically. On error the graph is exactly restored.
    pub fn commit(&mut self, transaction: &Transaction) -> Result<CommitReport> {
        let start = Instant::now();
        let backup = self.graph.clone();
        let seq = self.generation.saturating_add(1);
        let report = self.evaluate_transaction(transaction, seq, &backup, start);
        match report {
            Ok(report) => {
                self.generation = seq;
                self.stats.commits = self.stats.commits.saturating_add(1);
                self.stats.tx_ops = self.stats.tx_ops.saturating_add(transaction.len() as u64);
                self.stats.node_evaluations = self
                    .stats
                    .node_evaluations
                    .saturating_add(report.recomputed.len() as u64);
                self.stats.cache_hits = self
                    .stats
                    .cache_hits
                    .saturating_add(report.cache_hits.len() as u64);
                self.stats.changed_nodes = self
                    .stats
                    .changed_nodes
                    .saturating_add(report.changes.len() as u64);
                self.remember(&report);
                Ok(report)
            }
            Err(error) => {
                self.graph = backup;
                self.stats.failures = self.stats.failures.saturating_add(1);
                Err(error)
            }
        }
    }

    /// Evaluate every node as an audit rebuild. The graph topology must not
    /// change; on success the report should have no value changes if the
    /// incremental state was correct.
    pub fn rebuild(&mut self) -> Result<CommitReport> {
        let start = Instant::now();
        let backup = self.graph.clone();
        self.graph.mark_all_dirty();
        let seq = self.generation.saturating_add(1);
        let plan = dirty::plan_all(&self.graph);
        let result = match plan {
            Ok(plan) => self.evaluate_plan(seq, CommitKind::Rebuild, &backup, &plan, None, start),
            Err(error) => Err(error),
        };
        match result {
            Ok(report) => {
                self.generation = seq;
                self.stats.rebuilds = self.stats.rebuilds.saturating_add(1);
                self.stats.node_evaluations = self
                    .stats
                    .node_evaluations
                    .saturating_add(report.recomputed.len() as u64);
                self.stats.cache_hits = self
                    .stats
                    .cache_hits
                    .saturating_add(report.cache_hits.len() as u64);
                self.remember(&report);
                Ok(report)
            }
            Err(error) => {
                self.graph = backup;
                self.stats.failures = self.stats.failures.saturating_add(1);
                Err(error)
            }
        }
    }

    fn remember(&mut self, report: &CommitReport) {
        let summary = CommitSummary {
            seq: report.seq,
            kind: report.kind,
            ops: report.ops,
            added: report.added.len(),
            removed: report.removed.len(),
            dirty: report.dirty.len(),
            recomputed: report.recomputed.len(),
            cache_hits: report.cache_hits.len(),
            changed: report.changes.len(),
            trace: report.trace,
            elapsed_micros: report.elapsed_micros,
        };
        self.history.push_back(summary);
        while self.history.len() > MAX_REPORT_HISTORY {
            self.history.pop_front();
        }
        self.last_report = Some(report.clone());
    }

    fn evaluate_transaction(
        &mut self,
        transaction: &Transaction,
        seq: u64,
        previous: &Graph,
        start: Instant,
    ) -> Result<CommitReport> {
        let changes = transaction.apply_staged(&mut self.graph)?;
        cycle::check_acyclic(&self.graph)?;
        let plan = dirty::plan(&self.graph, &changes.roots())?;
        self.evaluate_plan(
            seq,
            CommitKind::Commit,
            previous,
            &plan,
            Some((transaction, &changes)),
            start,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn evaluate_plan(
        &mut self,
        seq: u64,
        kind: CommitKind,
        previous: &Graph,
        plan: &DirtyPlan,
        tx: Option<(&Transaction, &TxChanges)>,
        start: Instant,
    ) -> Result<CommitReport> {
        let mut recomputed = Vec::new();
        let mut cache_hits = Vec::new();
        let mut unchanged = Vec::new();

        for id in &plan.order {
            let (recipe, inputs) = {
                let node = self.graph.get(*id).ok_or_else(|| {
                    Error::new(ErrorKind::Corrupt, format!("planned node {id} vanished"))
                })?;
                (node.recipe(), node.inputs().to_vec())
            };
            if recipe.is_input() {
                if self.graph.get(*id).and_then(|node| node.value()).is_some() {
                    self.graph.mark_clean(*id)?;
                }
                continue;
            }

            let input_values: Vec<Option<Value>> = inputs
                .iter()
                .map(|input| {
                    self.graph
                        .get(*input)
                        .and_then(|node| node.value().cloned())
                })
                .collect();
            let read_plan =
                executor::plan_reads(recipe, &input_values).map_err(|error| error.at(*id))?;
            let mut read_values = Vec::with_capacity(read_plan.indices.len());
            let mut deps = Vec::with_capacity(read_plan.indices.len());
            for index in &read_plan.indices {
                let value = input_values
                    .get(*index)
                    .and_then(Option::clone)
                    .ok_or_else(|| {
                        Error::new(ErrorKind::Eval, format!("input {index} has no value")).at(*id)
                    })?;
                read_values.push(value);
                deps.push(
                    *inputs
                        .get(*index)
                        .ok_or_else(|| Error::new(ErrorKind::Corrupt, "read index out of range"))?,
                );
            }

            let mut cached = None;
            if let Some(cache) = self.cache.as_mut() {
                let refs: Vec<&Value> = read_values.iter().collect();
                let key = key_for(recipe, &refs).map_err(|error| error.at(*id))?;
                if let Lookup::Hit(value) = cache.get(key) {
                    cached = Some(value);
                }
            }

            let (value, hit) = match cached {
                Some(value) => (value, true),
                None => {
                    let value =
                        executor::evaluate(recipe, &read_values).map_err(|error| error.at(*id))?;
                    if let Some(cache) = self.cache.as_mut() {
                        let refs: Vec<&Value> = read_values.iter().collect();
                        if let Ok(key) = key_for(recipe, &refs) {
                            // Cache failures must never fail a computation.
                            let _ = cache.put(key, &value);
                        }
                    }
                    (value, false)
                }
            };

            self.graph.replace_deps(*id, deps)?;
            let changed = self.graph.set_computed(*id, value)?;
            if hit {
                cache_hits.push(*id);
            } else {
                recomputed.push(*id);
            }
            if !changed {
                unchanged.push(*id);
            }
        }

        self.graph.check_invariants()?;
        let changes = diff_graphs(previous, &self.graph);
        let tx_changes = tx.map(|(_, changes)| changes).cloned().unwrap_or_default();
        let trace = trace_hash(
            seq,
            kind,
            tx.map(|(transaction, _)| transaction),
            &tx_changes,
            plan,
            &changes,
            &self.graph,
        )?;
        let report = CommitReport {
            seq,
            kind,
            ops: tx.map(|(transaction, _)| transaction.len()).unwrap_or(0),
            added: tx_changes.added.clone(),
            removed: tx_changes.removed.clone(),
            renamed: tx_changes.renamed.clone(),
            roots: tx_changes.roots(),
            dirty: plan.dirty.iter().copied().collect(),
            order: plan.order.clone(),
            recomputed,
            cache_hits,
            unchanged,
            changes,
            trace,
            elapsed_micros: start.elapsed().as_micros().min(u128::from(u64::MAX)) as u64,
            cache_enabled: self.cache.is_some(),
        };
        Ok(report)
    }
}

fn diff_graphs(previous: &Graph, current: &Graph) -> Vec<NodeChange> {
    let mut ids = BTreeSet::new();
    ids.extend(previous.iter().map(|node| node.id()));
    ids.extend(current.iter().map(|node| node.id()));
    let mut changes = Vec::new();
    for id in ids {
        let old_node = previous.get(id);
        let new_node = current.get(id);
        let old_value = old_node.and_then(|node| node.value());
        let new_value = new_node.and_then(|node| node.value());
        let existence_changed = old_node.is_some() != new_node.is_some();
        if old_value == new_value && !existence_changed {
            continue;
        }
        let label = new_node
            .map(|node| node.label().to_string())
            .or_else(|| old_node.map(|node| node.label().to_string()))
            .unwrap_or_default();
        changes.push(NodeChange {
            node: id,
            label,
            old: old_value.cloned(),
            new: new_value.cloned(),
            old_revision: old_node.map(|node| node.revision()).unwrap_or(0),
            new_revision: new_node.map(|node| node.revision()).unwrap_or(0),
        });
    }
    changes
}

fn hash_value(value: &Value, hasher: &mut Hasher) -> Result<()> {
    let encoded = encode_value(value)?;
    let digest = sha256(&encoded);
    hasher.update(digest.as_bytes());
    Ok(())
}

fn hash_option(value: &Option<Value>, hasher: &mut Hasher) -> Result<()> {
    match value {
        Some(value) => {
            hasher.update(&[1]);
            hash_value(value, hasher)
        }
        None => {
            hasher.update(&[0]);
            Ok(())
        }
    }
}

fn put_bytes(hasher: &mut Hasher, bytes: &[u8]) {
    hasher.update(&(bytes.len() as u32).to_le_bytes());
    hasher.update(bytes);
}

fn put_ids(hasher: &mut Hasher, ids: &[NodeId]) {
    hasher.update(&(ids.len() as u32).to_le_bytes());
    for id in ids {
        hasher.update(&id.get().to_le_bytes());
    }
}

fn hash_ref(hasher: &mut Hasher, node: &NodeRef) {
    match node {
        NodeRef::Id(id) => {
            hasher.update(&[0]);
            hasher.update(&id.get().to_le_bytes());
        }
        NodeRef::Label(label) => {
            hasher.update(&[1]);
            put_bytes(hasher, label.as_bytes());
        }
    }
}

fn trace_hash(
    seq: u64,
    kind: CommitKind,
    transaction: Option<&Transaction>,
    changes: &TxChanges,
    plan: &DirtyPlan,
    diff: &[NodeChange],
    graph: &Graph,
) -> Result<Hash> {
    let mut hasher = Hasher::new();
    hasher.update(b"weave.trace.v1");
    hasher.update(&[1u8]);
    hasher.update(&seq.to_le_bytes());
    hasher.update(&[match kind {
        CommitKind::Commit => 0,
        CommitKind::Rebuild => 1,
    }]);
    match transaction {
        Some(transaction) => {
            hasher.update(&[1]);
            hasher.update(&(transaction.len() as u32).to_le_bytes());
            for op in transaction.ops() {
                match op {
                    TxOp::Add {
                        label,
                        recipe,
                        inputs,
                    } => {
                        hasher.update(&[1]);
                        put_bytes(&mut hasher, label.as_bytes());
                        put_bytes(&mut hasher, recipe.name().as_bytes());
                        hasher.update(&(inputs.len() as u32).to_le_bytes());
                        for input in inputs {
                            hash_ref(&mut hasher, input);
                        }
                    }
                    TxOp::SetValue { node, value } => {
                        hasher.update(&[2]);
                        hash_ref(&mut hasher, node);
                        hash_value(value, &mut hasher)?;
                    }
                    TxOp::SetInputs { node, inputs } => {
                        hasher.update(&[3]);
                        hash_ref(&mut hasher, node);
                        hasher.update(&(inputs.len() as u32).to_le_bytes());
                        for input in inputs {
                            hash_ref(&mut hasher, input);
                        }
                    }
                    TxOp::SetRecipe { node, recipe } => {
                        hasher.update(&[4]);
                        hash_ref(&mut hasher, node);
                        put_bytes(&mut hasher, recipe.name().as_bytes());
                    }
                    TxOp::Rename { node, label } => {
                        hasher.update(&[5]);
                        hash_ref(&mut hasher, node);
                        put_bytes(&mut hasher, label.as_bytes());
                    }
                    TxOp::Remove { node } => {
                        hasher.update(&[6]);
                        hash_ref(&mut hasher, node);
                    }
                }
            }
        }
        None => hasher.update(&[0]),
    }
    put_ids(&mut hasher, &changes.added);
    put_ids(&mut hasher, &changes.removed);
    put_ids(&mut hasher, &changes.renamed);
    put_ids(&mut hasher, &changes.roots());
    let dirty: Vec<NodeId> = plan.dirty.iter().copied().collect();
    put_ids(&mut hasher, &dirty);
    put_ids(&mut hasher, &plan.order);
    for change in diff {
        hasher.update(&change.node.get().to_le_bytes());
        hash_option(&change.old, &mut hasher)?;
        hash_option(&change.new, &mut hasher)?;
        hasher.update(&change.old_revision.to_le_bytes());
        hasher.update(&change.new_revision.to_le_bytes());
    }
    for id in &plan.order {
        hasher.update(&id.get().to_le_bytes());
        if let Some(node) = graph.get(*id) {
            put_bytes(&mut hasher, node.recipe().name().as_bytes());
            let deps: Vec<NodeId> = node.deps().to_vec();
            put_ids(&mut hasher, &deps);
            match node.value() {
                Some(value) => {
                    hasher.update(&[1]);
                    hash_value(value, &mut hasher)?;
                }
                None => hasher.update(&[0]),
            }
        }
    }
    Ok(hasher.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use weave_core::limits::{MAX_GRAPH_VALUE_BYTES, MAX_STRING_LEN};
    use weave_core::{NodeRef, Recipe, TxOp};

    fn build_chain() -> (Engine, NodeId, NodeId, NodeId) {
        let mut engine = Engine::new();
        let tx = Transaction::from_ops(vec![
            TxOp::add("a", Recipe::Const, vec![]),
            TxOp::set_value("a", Value::Int(2)),
            TxOp::add("b", Recipe::Mul, vec![NodeRef::label("a")]),
            TxOp::add("c", Recipe::Add, vec![NodeRef::label("b")]),
        ])
        .unwrap();
        let report = engine.commit(&tx).unwrap();
        assert_eq!(report.changed_count(), 3);
        let a = engine.graph().get_by_label("a").unwrap().id();
        let b = engine.graph().get_by_label("b").unwrap().id();
        let c = engine.graph().get_by_label("c").unwrap().id();
        (engine, a, b, c)
    }

    #[test]
    fn commit_evaluates_in_topological_order() {
        let (engine, a, b, c) = build_chain();
        assert_eq!(engine.graph().get(a).unwrap().value(), Some(&Value::Int(2)));
        assert_eq!(engine.graph().get(b).unwrap().value(), Some(&Value::Int(2)));
        assert_eq!(engine.graph().get(c).unwrap().value(), Some(&Value::Int(2)));
        assert!(engine.graph().check_invariants().is_ok());
    }

    #[test]
    fn only_affected_closure_recomputes() {
        let (mut engine, a, _, _) = build_chain();
        let before = engine.stats();
        let tx = Transaction::from_ops(vec![TxOp::set_value(a, Value::Int(3))]).unwrap();
        let report = engine.commit(&tx).unwrap();
        assert_eq!(
            report.dirty,
            vec![
                a,
                engine.graph().get_by_label("b").unwrap().id(),
                engine.graph().get_by_label("c").unwrap().id()
            ]
        );
        assert_eq!(report.recomputed.len(), 2);
        assert_eq!(report.cache_hits.len(), 0);
        assert_eq!(engine.stats().node_evaluations, before.node_evaluations + 2);
        assert_eq!(
            engine.graph().get_by_label("c").unwrap().value(),
            Some(&Value::Int(3))
        );
    }

    #[test]
    fn unchanged_value_is_reported() {
        let (mut engine, a, _, _) = build_chain();
        let tx = Transaction::from_ops(vec![TxOp::set_value(a, Value::Int(2))]).unwrap();
        let report = engine.commit(&tx).unwrap();
        assert_eq!(report.dirty.len(), 0);
        assert!(report.recomputed.is_empty());
        assert_eq!(engine.generation(), 2);
    }

    #[test]
    fn failed_evaluation_rolls_back_atomically() {
        let (mut engine, a, b, _) = build_chain();
        let before = engine.graph().get(b).unwrap().value().cloned();
        // `b` is a multiplication; feeding it a string makes evaluation fail.
        let tx =
            Transaction::from_ops(vec![TxOp::set_value(a, Value::Str("nope".into()))]).unwrap();
        let err = engine.commit(&tx).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Eval);
        assert_eq!(err.node(), Some(b));
        assert_eq!(engine.graph().get(b).unwrap().value(), before.as_ref());
        assert_eq!(engine.graph().get(a).unwrap().value(), Some(&Value::Int(2)));
        assert_eq!(engine.stats().failures, 1);
        assert_eq!(engine.generation(), 1);
        assert!(engine.graph().check_invariants().is_ok());
    }

    #[test]
    fn cycles_are_rejected_before_evaluation() {
        let (mut engine, a, _, _) = build_chain();
        let tx = Transaction::from_ops(vec![
            TxOp::SetRecipe {
                node: NodeRef::id(a),
                recipe: Recipe::List,
            },
            TxOp::SetInputs {
                node: NodeRef::id(a),
                inputs: vec![NodeRef::label("c")],
            },
        ])
        .unwrap();
        let err = engine.commit(&tx).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Cycle);
        assert_eq!(engine.graph().get(a).unwrap().recipe(), Recipe::Const);
    }

    #[test]
    fn dynamic_select_tracks_only_read_branch() {
        let mut engine = Engine::new();
        let tx = Transaction::from_ops(vec![
            TxOp::add("cond", Recipe::Const, vec![]),
            TxOp::set_value("cond", Value::Bool(true)),
            TxOp::add("left", Recipe::Const, vec![]),
            TxOp::set_value("left", Value::Int(10)),
            TxOp::add("right", Recipe::Const, vec![]),
            TxOp::set_value("right", Value::Int(20)),
            TxOp::add(
                "pick",
                Recipe::Select,
                vec![
                    NodeRef::label("cond"),
                    NodeRef::label("left"),
                    NodeRef::label("right"),
                ],
            ),
        ])
        .unwrap();
        let report = engine.commit(&tx).unwrap();
        let _ = report;
        let pick = engine.graph().get_by_label("pick").unwrap();
        assert_eq!(pick.value(), Some(&Value::Int(10)));
        assert_eq!(pick.deps().len(), 2);
        let right = engine.graph().get_by_label("right").unwrap().id();
        let left = engine.graph().get_by_label("left").unwrap().id();
        assert!(pick.deps().contains(&left));
        assert!(!pick.deps().contains(&right));

        // Changing the unread branch does not touch `pick`.
        let tx = Transaction::from_ops(vec![TxOp::set_value("right", Value::Int(21))]).unwrap();
        let report = engine.commit(&tx).unwrap();
        let pick_id = engine.graph().get_by_label("pick").unwrap().id();
        assert!(!report.dirty.contains(&pick_id));
        assert_eq!(
            engine.graph().get(pick_id).unwrap().value(),
            Some(&Value::Int(10))
        );

        // Flipping the condition recomputes `pick` and reveals the new branch.
        let tx = Transaction::from_ops(vec![TxOp::set_value("cond", Value::Bool(false))]).unwrap();
        let report = engine.commit(&tx).unwrap();
        assert!(report.dirty.contains(&pick_id));
        let pick = engine.graph().get(pick_id).unwrap();
        assert_eq!(pick.value(), Some(&Value::Int(21)));
        assert!(pick.deps().contains(&right));
        assert!(!pick.deps().contains(&left));
    }

    #[test]
    fn cache_hits_produce_same_values() {
        let (cached, _, _, _) = build_chain();
        let graph = cached.graph().clone();
        let mut cached_engine =
            Engine::from_graph_with_cache(graph, CacheConfig::memory()).unwrap();
        let first = cached_engine.rebuild().unwrap();
        assert_eq!(first.recomputed.len(), 2);
        assert!(first.cache_hits.is_empty());
        let c = cached_engine
            .graph()
            .get_by_label("c")
            .unwrap()
            .value()
            .cloned();
        assert_eq!(c, Some(Value::Int(2)));
        // Second rebuild is entirely cache served for computed nodes.
        let report = cached_engine.rebuild().unwrap();
        assert_eq!(report.recomputed.len(), 0);
        assert_eq!(report.cache_hits.len(), 2);
        assert_eq!(
            cached_engine
                .graph()
                .get_by_label("c")
                .unwrap()
                .value()
                .cloned(),
            c
        );
    }

    #[test]
    fn individual_cache_entries_can_be_removed() {
        let (engine, _, _, _) = build_chain();
        let mut cached =
            Engine::from_graph_with_cache(engine.graph().clone(), CacheConfig::memory()).unwrap();
        cached.rebuild().unwrap();
        let entries = cached.cache_entries().unwrap();
        assert!(!entries.is_empty());
        let key = entries[0].key;
        assert_eq!(cached.remove_cache_entry(key), Some(true));
        assert_eq!(cached.remove_cache_entry(key), Some(false));
        assert_eq!(cached.cache_stats().unwrap().entries, entries.len() - 1);
        assert_eq!(Engine::new().remove_cache_entry(key), None);
    }

    #[test]
    fn trace_is_deterministic_and_cache_independent() {
        fn run(engine: &mut Engine) -> (Hash, Hash, Hash) {
            let tx = Transaction::from_ops(vec![
                TxOp::add("a", Recipe::Const, vec![]),
                TxOp::set_value("a", Value::Int(4)),
                TxOp::add("b", Recipe::Mul, vec![NodeRef::label("a")]),
                TxOp::add("c", Recipe::Add, vec![NodeRef::label("b")]),
            ])
            .unwrap();
            let first = engine.commit(&tx).unwrap();
            let tx = Transaction::from_ops(vec![TxOp::set_value("a", Value::Int(5))]).unwrap();
            let second = engine.commit(&tx).unwrap();
            // Back to a key cached by the first commit.
            let tx = Transaction::from_ops(vec![TxOp::set_value("a", Value::Int(4))]).unwrap();
            let third = engine.commit(&tx).unwrap();
            (first.trace, second.trace, third.trace)
        }
        let mut plain = Engine::new();
        let mut cached = Engine::with_cache(CacheConfig::memory()).unwrap();
        assert_eq!(run(&mut plain), run(&mut cached));
        // The cache served the third commit; the trace still matches.
        assert!(!cached.last_report().unwrap().cache_hits.is_empty());
    }

    #[test]
    fn rebuild_as_full_reference_matches_incremental() {
        let (mut incremental, _, _, _) = build_chain();
        for value in [5, 7, 11, 13] {
            let tx = Transaction::from_ops(vec![TxOp::set_value("a", Value::Int(value))]).unwrap();
            incremental.commit(&tx).unwrap();
        }
        let mut reference = Engine::from_graph(incremental.graph().clone()).unwrap();
        let report = reference.rebuild().unwrap();
        assert!(report.changes.is_empty());
        for node in incremental.graph().iter() {
            let other = reference.graph().get(node.id()).unwrap();
            assert_eq!(node.value(), other.value());
        }
    }

    #[test]
    fn empty_transaction_is_a_noop_event() {
        let (mut engine, _, _, _) = build_chain();
        let report = engine.commit(&Transaction::new()).unwrap();
        assert_eq!(report.dirty.len(), 0);
        assert_eq!(report.changes.len(), 0);
        assert_eq!(report.seq, 2);
    }

    #[test]
    fn add_blank_input_succeeds_but_reading_it_fails() {
        let mut engine = Engine::new();
        let tx = Transaction::from_ops(vec![TxOp::add("blank", Recipe::Const, vec![])]).unwrap();
        let report = engine.commit(&tx).unwrap();
        let blank = engine.graph().get_by_label("blank").unwrap();
        assert_eq!(blank.state(), weave_core::NodeState::Empty);
        assert_eq!(report.added.len(), 1);

        let tx = Transaction::from_ops(vec![TxOp::add(
            "reader",
            Recipe::Len,
            vec![NodeRef::label("blank")],
        )])
        .unwrap();
        let err = engine.commit(&tx).unwrap_err();
        assert_eq!(err.kind(), ErrorKind::Eval);
        assert!(engine.graph().get_by_label("reader").is_none());
    }

    #[test]
    fn set_recomputes_only_dependents_of_changed_value() {
        let mut engine = Engine::new();
        let tx = Transaction::from_ops(vec![
            TxOp::add("a", Recipe::Const, vec![]),
            TxOp::set_value("a", Value::Int(1)),
            TxOp::add("b", Recipe::Add, vec![NodeRef::label("a")]),
            TxOp::add("x", Recipe::Const, vec![]),
            TxOp::set_value("x", Value::Int(9)),
            TxOp::add("y", Recipe::Mul, vec![NodeRef::label("x")]),
        ])
        .unwrap();
        engine.commit(&tx).unwrap();
        let tx = Transaction::from_ops(vec![TxOp::set_value("a", Value::Int(2))]).unwrap();
        let report = engine.commit(&tx).unwrap();
        let y = engine.graph().get_by_label("y").unwrap().id();
        assert!(!report.dirty.contains(&y));
    }

    #[test]
    fn removal_is_atomic_and_reported() {
        let (mut engine, _, _, c) = build_chain();
        let tx = Transaction::from_ops(vec![TxOp::Remove {
            node: NodeRef::id(c),
        }])
        .unwrap();
        let report = engine.commit(&tx).unwrap();
        assert_eq!(report.removed, vec![c]);
        assert_eq!(report.changes.len(), 1);
        assert!(engine.graph().get(c).is_none());
        let err = engine
            .commit(
                &Transaction::from_ops(vec![TxOp::Remove {
                    node: NodeRef::id(c),
                }])
                .unwrap(),
            )
            .unwrap_err();
        assert_eq!(err.kind(), ErrorKind::NotFound);
    }

    #[test]
    fn graph_budget_is_enforced_through_engine() {
        let mut engine = Engine::new();
        let tx = Transaction::from_ops(vec![
            TxOp::add("a", Recipe::Const, vec![]),
            TxOp::set_value("a", Value::Str("x".repeat(MAX_STRING_LEN))),
            TxOp::add("b", Recipe::Const, vec![]),
            TxOp::set_value("b", Value::Str("y".repeat(MAX_STRING_LEN))),
        ])
        .unwrap();
        engine.commit(&tx).unwrap();
        // The configured per-value limit is 1 MiB and the graph budget 64 MiB,
        // so many more values fit. A direct oversized value is refused.
        let tx = Transaction::from_ops(vec![
            TxOp::add("c", Recipe::Const, vec![]),
            TxOp::set_value(
                "c",
                Value::Blob(vec![1; weave_core::limits::MAX_BLOB_LEN + 1]),
            ),
        ])
        .unwrap();
        assert!(engine.commit(&tx).is_err());
        assert!(engine.graph().value_bytes() <= MAX_GRAPH_VALUE_BYTES);
    }
}
