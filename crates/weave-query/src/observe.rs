//! Bounded observers over engine change reports.
//!
//! Observers never poll the graph: the engine reports exactly which values
//! changed, and a watcher receives one event per matching change. Queues are
//! bounded; overflow drops the oldest event and is counted, never hidden.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use weave_core::error::{limit, Error, ErrorKind, Result};
use weave_core::limits::{MAX_NODES, MAX_OBSERVERS, MAX_OBSERVER_EVENTS};
use weave_core::{NodeId, Value};
use weave_sched::CommitReport;

/// A single value change as seen by an observer.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ChangeEvent {
    /// Monotonic hub event number.
    pub seq: u64,
    /// Engine event sequence.
    pub tx_seq: u64,
    /// Node id.
    pub node: NodeId,
    /// Label at change time.
    pub label: String,
    /// Previous value.
    pub old: Option<Value>,
    /// New value.
    pub new: Option<Value>,
    /// New revision (or previous revision for a removal).
    pub revision: u64,
}

/// Observer queue counters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ObserverStats {
    /// Events waiting in the queue.
    pub queued: usize,
    /// Events dropped because the queue was full.
    pub dropped: u64,
    /// Number of watched nodes, or 0 for all nodes.
    pub watching: usize,
}

#[derive(Clone, Debug)]
struct Watcher {
    filter: Option<BTreeSet<NodeId>>,
    queue: VecDeque<ChangeEvent>,
    dropped: u64,
}

impl Watcher {
    fn matches(&self, node: NodeId) -> bool {
        match &self.filter {
            None => true,
            Some(nodes) => nodes.contains(&node),
        }
    }
}

/// A bounded set of observers.
#[derive(Clone, Debug)]
pub struct ObserverHub {
    next_id: u64,
    next_event: u64,
    watchers: BTreeMap<u64, Watcher>,
    max_watchers: usize,
    max_events: usize,
}

impl Default for ObserverHub {
    fn default() -> Self {
        ObserverHub::new()
    }
}

impl ObserverHub {
    /// Empty hub with documented limits.
    pub fn new() -> Self {
        ObserverHub {
            next_id: 1,
            next_event: 1,
            watchers: BTreeMap::new(),
            max_watchers: MAX_OBSERVERS,
            max_events: MAX_OBSERVER_EVENTS,
        }
    }

    /// Override watcher and per-watcher event limits.
    pub fn with_limits(mut self, max_watchers: usize, max_events: usize) -> Self {
        self.max_watchers = max_watchers.min(MAX_OBSERVERS);
        self.max_events = max_events.min(MAX_OBSERVER_EVENTS).max(1);
        self
    }

    /// Number of watchers.
    pub fn len(&self) -> usize {
        self.watchers.len()
    }

    /// True when there are no watchers.
    pub fn is_empty(&self) -> bool {
        self.watchers.is_empty()
    }

    /// Subscribe to all changes (`None`) or a specific node set.
    pub fn subscribe(&mut self, filter: Option<Vec<NodeId>>) -> Result<u64> {
        if self.watchers.len() >= self.max_watchers {
            return Err(limit("observers", self.max_watchers));
        }
        let filter = match filter {
            None => None,
            Some(nodes) => {
                if nodes.len() > MAX_NODES {
                    return Err(limit("observer nodes", MAX_NODES));
                }
                Some(nodes.into_iter().collect())
            }
        };
        let id = self.next_id;
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| limit("observer ids", u64::MAX as usize))?;
        self.watchers.insert(
            id,
            Watcher {
                filter,
                queue: VecDeque::new(),
                dropped: 0,
            },
        );
        Ok(id)
    }

    /// Remove a watcher.
    pub fn unsubscribe(&mut self, id: u64) -> Result<()> {
        self.watchers
            .remove(&id)
            .map(|_| ())
            .ok_or_else(|| Error::new(ErrorKind::NotFound, format!("observer {id} not found")))
    }

    /// Deliver report changes to every matching watcher. Returns the number of
    /// events enqueued (including events that pushed out an older one).
    pub fn notify(&mut self, report: &CommitReport) -> usize {
        let mut delivered = 0;
        let mut seq = self.next_event;
        for watcher in self.watchers.values_mut() {
            for change in &report.changes {
                if !watcher.matches(change.node) {
                    continue;
                }
                if watcher.queue.len() >= self.max_events {
                    watcher.queue.pop_front();
                    watcher.dropped = watcher.dropped.saturating_add(1);
                }
                watcher.queue.push_back(ChangeEvent {
                    seq,
                    tx_seq: report.seq,
                    node: change.node,
                    label: change.label.clone(),
                    old: change.old.clone(),
                    new: change.new.clone(),
                    revision: change.new_revision,
                });
                seq = seq.saturating_add(1);
                delivered += 1;
            }
        }
        self.next_event = seq;
        delivered
    }

    /// Remove and return up to `max` queued events.
    pub fn drain(&mut self, id: u64, max: usize) -> Result<Vec<ChangeEvent>> {
        let watcher = self
            .watchers
            .get_mut(&id)
            .ok_or_else(|| Error::new(ErrorKind::NotFound, format!("observer {id} not found")))?;
        let count = max.min(watcher.queue.len());
        Ok(watcher.queue.drain(..count).collect())
    }

    /// Clone the queued events without removing them.
    pub fn peek(&self, id: u64) -> Result<Vec<ChangeEvent>> {
        let watcher = self
            .watchers
            .get(&id)
            .ok_or_else(|| Error::new(ErrorKind::NotFound, format!("observer {id} not found")))?;
        Ok(watcher.queue.iter().cloned().collect())
    }

    /// Observer counters.
    pub fn stats(&self, id: u64) -> Option<ObserverStats> {
        self.watchers.get(&id).map(|watcher| ObserverStats {
            queued: watcher.queue.len(),
            dropped: watcher.dropped,
            watching: watcher.filter.as_ref().map(BTreeSet::len).unwrap_or(0),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use weave_core::{Graph, NodeSpec, Recipe, Transaction, TxOp};
    use weave_sched::Engine;

    fn engine() -> (Engine, NodeId, NodeId, NodeId) {
        let mut graph = Graph::new();
        let a = graph
            .add(NodeSpec::new("a", Recipe::Const, vec![]).unwrap())
            .unwrap();
        let b = graph
            .add(NodeSpec::new("b", Recipe::Mul, vec![a]).unwrap())
            .unwrap();
        let c = graph
            .add(NodeSpec::new("c", Recipe::Add, vec![b]).unwrap())
            .unwrap();
        graph.set_value(a, Value::Int(3)).unwrap();
        let mut engine = Engine::from_graph(graph).unwrap();
        engine.rebuild().unwrap();
        (engine, a, b, c)
    }

    #[test]
    fn all_watcher_receives_each_change() {
        let (mut engine, a, _, _) = engine();
        let mut hub = ObserverHub::new();
        let id = hub.subscribe(None).unwrap();
        let tx = Transaction::from_ops(vec![TxOp::set_value(a, Value::Int(4))]).unwrap();
        let report = engine.commit(&tx).unwrap();
        let delivered = hub.notify(&report);
        assert_eq!(delivered, report.changes.len());
        let events = hub.drain(id, 100).unwrap();
        assert_eq!(events.len(), report.changes.len());
        assert!(events.iter().all(|event| event.tx_seq == report.seq));
        assert!(events
            .iter()
            .any(|event| event.node == a && event.new == Some(Value::Int(4))));
        assert!(hub.stats(id).unwrap().queued == 0);
    }

    #[test]
    fn filtered_watcher_only_gets_selected_nodes() {
        let (mut engine, a, b, _) = engine();
        let mut hub = ObserverHub::new();
        let only_b = hub.subscribe(Some(vec![b])).unwrap();
        let tx = Transaction::from_ops(vec![TxOp::set_value(a, Value::Int(9))]).unwrap();
        let report = engine.commit(&tx).unwrap();
        hub.notify(&report);
        let events = hub.drain(only_b, 10).unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].node, b);
        assert_eq!(hub.stats(only_b).unwrap().watching, 1);
    }

    #[test]
    fn no_change_means_no_events() {
        let (mut engine, a, _, _) = engine();
        let mut hub = ObserverHub::new();
        let id = hub.subscribe(None).unwrap();
        let tx = Transaction::from_ops(vec![TxOp::set_value(a, Value::Int(3))]).unwrap();
        let report = engine.commit(&tx).unwrap();
        assert_eq!(hub.notify(&report), 0);
        assert!(hub.peek(id).unwrap().is_empty());
    }

    #[test]
    fn queue_is_bounded_and_counts_drops() {
        let (mut engine, a, _, _) = engine();
        let mut hub = ObserverHub::new().with_limits(4, 2);
        let id = hub.subscribe(None).unwrap();
        for value in 10..14 {
            let tx = Transaction::from_ops(vec![TxOp::set_value(a, Value::Int(value))]).unwrap();
            let report = engine.commit(&tx).unwrap();
            hub.notify(&report);
        }
        let stats = hub.stats(id).unwrap();
        assert_eq!(stats.queued, 2);
        assert!(stats.dropped > 0);
        let events = hub.drain(id, 100).unwrap();
        assert_eq!(events.len(), 2);
        // The newest events remain.
        assert_eq!(events.last().unwrap().new, Some(Value::Int(13)));
    }

    #[test]
    fn unsubscribe_and_unknown_ids() {
        let mut hub = ObserverHub::new();
        let id = hub.subscribe(None).unwrap();
        assert_eq!(hub.len(), 1);
        hub.unsubscribe(id).unwrap();
        assert!(hub.is_empty());
        assert!(hub.drain(id, 1).is_err());
        assert!(hub.stats(id).is_none());
    }

    #[test]
    fn watcher_limit_is_enforced() {
        let mut hub = ObserverHub::new().with_limits(1, 4);
        hub.subscribe(None).unwrap();
        assert!(hub.subscribe(None).is_err());
    }

    #[test]
    fn removal_is_reported_with_old_value() {
        let (mut engine, _, _, c) = engine();
        let mut hub = ObserverHub::new();
        let id = hub.subscribe(None).unwrap();
        let tx = Transaction::from_ops(vec![TxOp::Remove {
            node: weave_core::NodeRef::id(c),
        }])
        .unwrap();
        let report = engine.commit(&tx).unwrap();
        hub.notify(&report);
        let events = hub.drain(id, 10).unwrap();
        assert!(events
            .iter()
            .any(|event| event.node == c && event.new.is_none() && event.old.is_some()));
    }
}
