//! Live incremental queries.
//!
//! A query is a small aggregation over a declared set of nodes. It recomputes
//! only when one of those nodes changes and keeps its previous result if an
//! unrelated node changes. Query evaluation reuses the pure recipe executor, so
//! numeric limits and error semantics match the graph.

use std::collections::{BTreeMap, BTreeSet};
use weave_core::error::{limit, Error, ErrorKind, Result};
use weave_core::limits::{MAX_INPUTS, MAX_QUERIES, MAX_QUERY_NAME};
use weave_core::{Graph, NodeId, Recipe, Value};
use weave_sched::executor;

/// Supported live aggregation.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum QueryKind {
    /// Numeric sum (a single list input is flattened).
    Sum,
    /// Number of inputs, or length of a single list/string/blob.
    Count,
    /// Numeric minimum.
    Min,
    /// Numeric maximum.
    Max,
    /// Collect input values into a list.
    Collect,
    /// True when any input is truthy.
    Any,
    /// True when every input is truthy.
    All,
}

impl QueryKind {
    /// Stable lowercase name.
    pub fn name(self) -> &'static str {
        match self {
            QueryKind::Sum => "sum",
            QueryKind::Count => "count",
            QueryKind::Min => "min",
            QueryKind::Max => "max",
            QueryKind::Collect => "collect",
            QueryKind::Any => "any",
            QueryKind::All => "all",
        }
    }

    /// Parse a query kind.
    pub fn parse(text: &str) -> Option<Self> {
        let normalized = text.trim().to_ascii_lowercase();
        [
            QueryKind::Sum,
            QueryKind::Count,
            QueryKind::Min,
            QueryKind::Max,
            QueryKind::Collect,
            QueryKind::Any,
            QueryKind::All,
        ]
        .into_iter()
        .find(|kind| kind.name() == normalized)
    }

    fn recipe(self) -> Recipe {
        match self {
            QueryKind::Sum => Recipe::Sum,
            QueryKind::Count => Recipe::Count,
            QueryKind::Min => Recipe::Min,
            QueryKind::Max => Recipe::Max,
            QueryKind::Collect => Recipe::List,
            QueryKind::Any => Recipe::Any,
            QueryKind::All => Recipe::All,
        }
    }
}

/// A live query definition and current result.
#[derive(Clone, Debug)]
pub struct LiveQuery {
    id: u64,
    name: String,
    kind: QueryKind,
    inputs: Vec<NodeId>,
    value: Option<Value>,
    error: Option<String>,
    version: u64,
    recomputations: u64,
    last_updated_seq: u64,
}

impl LiveQuery {
    /// Stable query id.
    pub fn id(&self) -> u64 {
        self.id
    }

    /// Unique display name.
    pub fn name(&self) -> &str {
        &self.name
    }

    /// Aggregation kind.
    pub fn kind(&self) -> QueryKind {
        self.kind
    }

    /// Watched node ids.
    pub fn inputs(&self) -> &[NodeId] {
        &self.inputs
    }

    /// Current result, cleared if the last evaluation failed.
    pub fn value(&self) -> Option<&Value> {
        self.value.as_ref()
    }

    /// Last evaluation error, if any.
    pub fn error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    /// Number of times this query has been recomputed.
    pub fn recomputations(&self) -> u64 {
        self.recomputations
    }

    /// Engine event sequence of the last recomputation.
    pub fn last_updated_seq(&self) -> u64 {
        self.last_updated_seq
    }

    /// Value version, incremented on a result change.
    pub fn version(&self) -> u64 {
        self.version
    }
}

/// Result of refreshing one query.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QueryUpdate {
    /// Query id.
    pub id: u64,
    /// Query name.
    pub name: String,
    /// Kind.
    pub kind: QueryKind,
    /// New value, or `None` after an evaluation error.
    pub value: Option<Value>,
    /// Error text when evaluation failed.
    pub error: Option<String>,
    /// True when the value actually changed.
    pub changed: bool,
    /// Lifetime recomputations.
    pub recomputations: u64,
}

/// A bounded collection of live queries with unique names.
#[derive(Clone, Debug)]
pub struct QuerySet {
    queries: BTreeMap<u64, LiveQuery>,
    next_id: u64,
    max_queries: usize,
}

impl Default for QuerySet {
    fn default() -> Self {
        QuerySet::new()
    }
}

impl QuerySet {
    /// Empty query set.
    pub fn new() -> Self {
        QuerySet {
            queries: BTreeMap::new(),
            next_id: 1,
            max_queries: MAX_QUERIES,
        }
    }

    /// Override the query limit (clamped to the hard maximum).
    pub fn with_limit(mut self, max: usize) -> Self {
        self.max_queries = max.min(MAX_QUERIES);
        self
    }

    /// Number of queries.
    pub fn len(&self) -> usize {
        self.queries.len()
    }

    /// True when there are no queries.
    pub fn is_empty(&self) -> bool {
        self.queries.is_empty()
    }

    /// Look up a query.
    pub fn get(&self, id: u64) -> Option<&LiveQuery> {
        self.queries.get(&id)
    }

    /// Queries in id order.
    pub fn list(&self) -> Vec<&LiveQuery> {
        self.queries.values().collect()
    }

    /// Add and immediately evaluate a query.
    pub fn add(
        &mut self,
        name: &str,
        kind: QueryKind,
        inputs: Vec<NodeId>,
        graph: &Graph,
        seq: u64,
    ) -> Result<u64> {
        if self.queries.len() >= self.max_queries {
            return Err(limit("queries", self.max_queries));
        }
        if name.is_empty() || name.len() > MAX_QUERY_NAME {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                format!("query name must be 1..={MAX_QUERY_NAME} bytes"),
            ));
        }
        if name.chars().any(char::is_control) {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                "query name must not contain control characters",
            ));
        }
        if self.queries.values().any(|query| query.name() == name) {
            return Err(Error::new(
                ErrorKind::Duplicate,
                format!("query `{name}` already exists"),
            ));
        }
        if inputs.is_empty() || inputs.len() > MAX_INPUTS {
            return Err(limit("query inputs", MAX_INPUTS));
        }
        let mut seen = BTreeSet::new();
        for input in &inputs {
            if graph.get(*input).is_none() {
                return Err(Error::new(
                    ErrorKind::NotFound,
                    format!("query input {input} not found"),
                ));
            }
            if !seen.insert(*input) {
                return Err(Error::new(
                    ErrorKind::InvalidValue,
                    format!("duplicate query input {input}"),
                ));
            }
        }
        let value = evaluate_query(kind, &inputs, graph)?;
        let id = self.next_id;
        self.next_id = self
            .next_id
            .checked_add(1)
            .ok_or_else(|| limit("query ids", u64::MAX as usize))?;
        self.queries.insert(
            id,
            LiveQuery {
                id,
                name: name.to_string(),
                kind,
                inputs,
                value: Some(value),
                error: None,
                version: 1,
                recomputations: 1,
                last_updated_seq: seq,
            },
        );
        Ok(id)
    }

    /// Remove a query.
    pub fn remove(&mut self, id: u64) -> Result<LiveQuery> {
        self.queries
            .remove(&id)
            .ok_or_else(|| Error::new(ErrorKind::NotFound, format!("query {id} not found")))
    }

    /// Recompute queries whose inputs intersect `changed`.
    ///
    /// Unrelated queries are untouched. If a touched query fails to evaluate,
    /// its value is cleared and the error is reported rather than serving stale
    /// data.
    pub fn refresh(
        &mut self,
        changed: &BTreeSet<NodeId>,
        graph: &Graph,
        seq: u64,
    ) -> Vec<QueryUpdate> {
        let ids: Vec<u64> = self.queries.keys().copied().collect();
        let mut updates = Vec::new();
        for id in ids {
            let Some(query) = self.queries.get_mut(&id) else {
                continue;
            };
            if !query.inputs.iter().any(|input| changed.contains(input)) {
                continue;
            }
            query.recomputations = query.recomputations.saturating_add(1);
            query.last_updated_seq = seq;
            match evaluate_query(query.kind, &query.inputs, graph) {
                Ok(value) => {
                    let changed_value = query.value.as_ref() != Some(&value);
                    if changed_value {
                        query.version = query.version.saturating_add(1);
                    }
                    query.value = Some(value.clone());
                    query.error = None;
                    updates.push(QueryUpdate {
                        id,
                        name: query.name.clone(),
                        kind: query.kind,
                        value: Some(value),
                        error: None,
                        changed: changed_value,
                        recomputations: query.recomputations,
                    });
                }
                Err(error) => {
                    let had_value = query.value.is_some();
                    query.value = None;
                    query.error = Some(error.message().to_string());
                    if had_value {
                        query.version = query.version.saturating_add(1);
                    }
                    updates.push(QueryUpdate {
                        id,
                        name: query.name.clone(),
                        kind: query.kind,
                        value: None,
                        error: Some(error.message().to_string()),
                        changed: had_value,
                        recomputations: query.recomputations,
                    });
                }
            }
        }
        updates
    }
}

fn evaluate_query(kind: QueryKind, inputs: &[NodeId], graph: &Graph) -> Result<Value> {
    let mut values = Vec::with_capacity(inputs.len());
    for input in inputs {
        let node = graph
            .get(*input)
            .ok_or_else(|| Error::new(ErrorKind::NotFound, format!("node {input} not found")))?;
        let value = node.value().cloned().ok_or_else(|| {
            Error::new(ErrorKind::Eval, format!("query input {input} has no value")).at(*input)
        })?;
        values.push(value);
    }
    executor::evaluate(kind.recipe(), &values)
}

#[cfg(test)]
mod tests {
    use super::*;
    use weave_core::{NodeRef, NodeSpec, Transaction, TxOp};

    fn base_graph() -> (Graph, NodeId, NodeId, NodeId) {
        let mut graph = Graph::new();
        let a = graph
            .add(NodeSpec::new("a", Recipe::Const, vec![]).unwrap())
            .unwrap();
        let b = graph
            .add(NodeSpec::new("b", Recipe::Const, vec![]).unwrap())
            .unwrap();
        let c = graph
            .add(NodeSpec::new("c", Recipe::Add, vec![a, b]).unwrap())
            .unwrap();
        graph.set_value(a, Value::Int(2)).unwrap();
        graph.set_value(b, Value::Int(3)).unwrap();
        let _ = c;
        (graph, a, b, c)
    }

    #[test]
    fn adds_and_evaluates_queries() {
        let (graph, a, b, _) = base_graph();
        let mut set = QuerySet::new();
        let sum = set
            .add("total", QueryKind::Sum, vec![a, b], &graph, 1)
            .unwrap();
        assert_eq!(set.get(sum).unwrap().value(), Some(&Value::Int(5)));
        let collect = set
            .add("all", QueryKind::Collect, vec![a, b], &graph, 1)
            .unwrap();
        assert_eq!(
            set.get(collect).unwrap().value(),
            Some(&Value::List(vec![Value::Int(2), Value::Int(3)]))
        );
        let count = set
            .add("count", QueryKind::Count, vec![a, b], &graph, 1)
            .unwrap();
        assert_eq!(set.get(count).unwrap().value(), Some(&Value::Int(2)));
        assert_eq!(set.len(), 3);
    }

    #[test]
    fn refresh_only_touches_dependent_queries() {
        let (mut graph, a, _, _) = base_graph();
        let mut set = QuerySet::new();
        let aq = set
            .add("a-sum", QueryKind::Sum, vec![a], &graph, 1)
            .unwrap();
        let other = set
            .add(
                "other",
                QueryKind::Sum,
                vec![graph.get_by_label("b").unwrap().id()],
                &graph,
                1,
            )
            .unwrap();
        let before_other = set.get(other).unwrap().recomputations();
        graph.set_value(a, Value::Int(10)).unwrap();
        let updates = set.refresh(&BTreeSet::from([a]), &graph, 2);
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].id, aq);
        assert_eq!(updates[0].value, Some(Value::Int(10)));
        assert!(updates[0].changed);
        assert_eq!(set.get(other).unwrap().recomputations(), before_other);
    }

    #[test]
    fn unrelated_change_does_not_recompute() {
        let (mut graph, _, _, _) = base_graph();
        let mut set = QuerySet::new();
        let a = graph.get_by_label("a").unwrap().id();
        set.add("a", QueryKind::Sum, vec![a], &graph, 1).unwrap();
        let unrelated = graph
            .add(NodeSpec::new("unrelated", Recipe::Const, vec![]).unwrap())
            .unwrap();
        graph.set_value(unrelated, Value::Int(1)).unwrap();
        let updates = set.refresh(&BTreeSet::from([unrelated]), &graph, 2);
        assert!(updates.is_empty());
    }

    #[test]
    fn query_error_clears_value() {
        let (mut graph, a, b, _) = base_graph();
        let mut set = QuerySet::new();
        let sum = set
            .add("sum", QueryKind::Sum, vec![a, b], &graph, 1)
            .unwrap();
        graph.set_value(a, Value::Str("no".into())).unwrap();
        let updates = set.refresh(&BTreeSet::from([a]), &graph, 2);
        assert_eq!(updates.len(), 1);
        assert!(updates[0].error.is_some());
        assert_eq!(updates[0].value, None);
        assert_eq!(set.get(sum).unwrap().value(), None);
        assert_eq!(set.get(sum).unwrap().version(), 2);
    }

    #[test]
    fn add_rejects_invalid_definitions() {
        let (graph, a, b, _) = base_graph();
        let mut set = QuerySet::new();
        assert!(set.add("x", QueryKind::Sum, vec![a], &graph, 1).is_ok());
        assert!(set.add("x", QueryKind::Sum, vec![b], &graph, 1).is_err());
        assert!(set
            .add(
                "bad",
                QueryKind::Sum,
                vec![NodeId::from_raw(999)],
                &graph,
                1
            )
            .is_err());
        assert!(set.add("empty", QueryKind::Sum, vec![], &graph, 1).is_err());
        assert!(set
            .add("dup", QueryKind::Sum, vec![a, a], &graph, 1)
            .is_err());
        assert!(set
            .add(
                &"x".repeat(MAX_QUERY_NAME + 1),
                QueryKind::Sum,
                vec![a],
                &graph,
                1
            )
            .is_err());
    }

    #[test]
    fn query_limit_is_enforced() {
        let (graph, a, _, _) = base_graph();
        let mut set = QuerySet::new().with_limit(2);
        set.add("one", QueryKind::Sum, vec![a], &graph, 1).unwrap();
        set.add("two", QueryKind::Sum, vec![a], &graph, 1).unwrap();
        assert!(set
            .add("three", QueryKind::Sum, vec![a], &graph, 1)
            .is_err());
    }

    #[test]
    fn kinds_roundtrip() {
        for kind in [
            QueryKind::Sum,
            QueryKind::Count,
            QueryKind::Min,
            QueryKind::Max,
            QueryKind::Collect,
            QueryKind::Any,
            QueryKind::All,
        ] {
            assert_eq!(QueryKind::parse(kind.name()), Some(kind));
        }
        assert_eq!(QueryKind::parse("nope"), None);
    }

    #[test]
    fn evaluate_after_real_engine_commit() {
        let mut graph = Graph::new();
        let a = graph
            .add(NodeSpec::new("a", Recipe::Const, vec![]).unwrap())
            .unwrap();
        let mut engine = weave_sched::Engine::from_graph(graph.clone()).unwrap();
        let tx = Transaction::from_ops(vec![
            TxOp::set_value(a, Value::Int(4)),
            TxOp::add("b", Recipe::Mul, vec![NodeRef::label("a")]),
        ])
        .unwrap();
        let report = engine.commit(&tx).unwrap();
        let mut set = QuerySet::new();
        let b = engine.graph().get_by_label("b").unwrap().id();
        set.add("b", QueryKind::Sum, vec![b], engine.graph(), report.seq)
            .unwrap();
        assert_eq!(set.list()[0].value(), Some(&Value::Int(4)));
        let tx = Transaction::from_ops(vec![TxOp::set_value(a, Value::Int(7))]).unwrap();
        let report = engine.commit(&tx).unwrap();
        let changed: BTreeSet<NodeId> = report.dirty.iter().copied().collect();
        let updates = set.refresh(&changed, engine.graph(), report.seq);
        assert_eq!(updates.len(), 1);
        assert_eq!(updates[0].value, Some(Value::Int(7)));
    }
}
