//! Built-in demo graphs for the Studio.
//!
//! The scenarios are ordinary Weave graphs built through the public core API.
//! Nothing about the demo is special-cased in the engine: editing a cell is a
//! normal transaction and the invalidation path is whatever the observed
//! dependency edges say.

use weave_core::error::{Error, ErrorKind, Result};
use weave_core::{Graph, NodeId, NodeSpec, Recipe, Value};
use weave_query::QueryKind;

/// How the Studio should present a cell.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CellRole {
    /// Editable const input.
    Input,
    /// Computed headline result.
    Result,
    /// Supporting computed value.
    Detail,
}

impl CellRole {
    /// Stable lowercase role.
    pub fn as_str(self) -> &'static str {
        match self {
            CellRole::Input => "input",
            CellRole::Result => "result",
            CellRole::Detail => "detail",
        }
    }
}

/// One dashboard cell.
#[derive(Clone, Debug)]
pub struct DemoCell {
    /// Node label.
    pub label: String,
    /// Zero-based grid row.
    pub row: u32,
    /// Zero-based grid column.
    pub col: u32,
    /// Presentation role.
    pub role: CellRole,
    /// Short explanation.
    pub hint: String,
}

/// A query installed when the scenario loads.
#[derive(Clone, Debug)]
pub struct DemoQuery {
    /// Display name.
    pub name: String,
    /// Aggregation.
    pub kind: QueryKind,
    /// Input labels.
    pub inputs: Vec<String>,
}

/// Scenario metadata and layout.
#[derive(Clone, Debug)]
pub struct Demo {
    /// Stable id.
    pub id: String,
    /// Display title.
    pub title: String,
    /// One-paragraph description.
    pub description: String,
    /// Grid cells.
    pub cells: Vec<DemoCell>,
    /// Notes shown in the UI.
    pub notes: Vec<String>,
    /// Initial live queries.
    pub queries: Vec<DemoQuery>,
}

/// Metadata for the scenario picker.
#[derive(Clone, Debug)]
pub struct ScenarioInfo {
    /// Stable id.
    pub id: String,
    /// Display title.
    pub title: String,
    /// Description.
    pub description: String,
}

/// All built-in scenarios.
pub fn scenarios() -> Vec<ScenarioInfo> {
    vec![
        ScenarioInfo {
            id: "spreadsheet".into(),
            title: "Margin spreadsheet".into(),
            description:
                "A live three-row sheet with totals, tax, averages and two dynamic branches. Edit any input cell to see the exact affected subgraph."
                    .into(),
        },
        ScenarioInfo {
            id: "metrics".into(),
            title: "Service pulse".into(),
            description:
                "A service health dashboard where rates, thresholds and status labels are all nodes. Change an input and watch only the dependent metrics recompute."
                    .into(),
        },
    ]
}

/// Default scenario id.
pub const DEFAULT_SCENARIO: &str = "spreadsheet";

/// Build a scenario graph and its UI metadata.
pub fn build(id: &str) -> Result<(Graph, Demo)> {
    match id {
        "spreadsheet" => spreadsheet(),
        "metrics" => metrics(),
        _ => Err(Error::new(
            ErrorKind::NotFound,
            format!("unknown scenario `{id}`"),
        )),
    }
}

fn input(graph: &mut Graph, label: &str, value: Value) -> Result<NodeId> {
    let id = graph.add(NodeSpec::new(label, Recipe::Const, vec![])?)?;
    graph.set_value(id, value)?;
    Ok(id)
}

fn node(graph: &mut Graph, label: &str, recipe: Recipe, inputs: Vec<NodeId>) -> Result<NodeId> {
    graph.add(NodeSpec::new(label, recipe, inputs)?)
}

fn cell(label: &str, row: u32, col: u32, role: CellRole, hint: &str) -> DemoCell {
    DemoCell {
        label: label.into(),
        row,
        col,
        role,
        hint: hint.into(),
    }
}

fn query(name: &str, kind: QueryKind, inputs: &[&str]) -> DemoQuery {
    DemoQuery {
        name: name.into(),
        kind,
        inputs: inputs.iter().map(|value| (*value).to_string()).collect(),
    }
}

fn spreadsheet() -> Result<(Graph, Demo)> {
    let mut graph = Graph::new();
    let a1 = input(&mut graph, "A1", Value::Int(12))?;
    let b1 = input(&mut graph, "B1", Value::Int(4))?;
    let a2 = input(&mut graph, "A2", Value::Int(7))?;
    let b2 = input(&mut graph, "B2", Value::Int(6))?;
    let a3 = input(&mut graph, "A3", Value::Int(9))?;
    let b3 = input(&mut graph, "B3", Value::Int(5))?;
    let rate = input(&mut graph, "Tax rate", Value::Float(0.08))?;

    let row1 = node(&mut graph, "Row 1", Recipe::Add, vec![a1, b1])?;
    let row2 = node(&mut graph, "Row 2", Recipe::Add, vec![a2, b2])?;
    let row3 = node(&mut graph, "Row 3", Recipe::Add, vec![a3, b3])?;
    let total_a = node(&mut graph, "Total A", Recipe::Sum, vec![a1, a2, a3])?;
    let total_b = node(&mut graph, "Total B", Recipe::Sum, vec![b1, b2, b3])?;
    let grand = node(&mut graph, "Grand", Recipe::Add, vec![total_a, total_b])?;
    let tax = node(&mut graph, "Tax", Recipe::Mul, vec![grand, rate])?;
    let with_tax = node(&mut graph, "With tax", Recipe::Add, vec![grand, tax])?;
    let rows = node(&mut graph, "Rows", Recipe::List, vec![row1, row2, row3])?;
    let row_count = node(&mut graph, "Row count", Recipe::Count, vec![rows])?;
    let _average = node(
        &mut graph,
        "Average",
        Recipe::Div,
        vec![with_tax, row_count],
    )?;
    let _min_row = node(&mut graph, "Min row", Recipe::Min, vec![rows])?;
    let _max_row = node(&mut graph, "Max row", Recipe::Max, vec![rows])?;
    let threshold = input(&mut graph, "High threshold", Value::Float(45.0))?;
    let high = node(&mut graph, "High", Recipe::Gt, vec![with_tax, threshold])?;
    let high_text = input(&mut graph, "High label", Value::Str("HIGH".into()))?;
    let low_text = input(&mut graph, "Low label", Value::Str("LOW".into()))?;
    let _status = node(
        &mut graph,
        "Status",
        Recipe::Select,
        vec![high, high_text, low_text],
    )?;
    let _pick = node(
        &mut graph,
        "Pick",
        Recipe::Select,
        vec![high, with_tax, grand],
    )?;
    let _positive = node(&mut graph, "Positive", Recipe::All, vec![rows])?;

    let demo = Demo {
        id: "spreadsheet".into(),
        title: "Margin spreadsheet".into(),
        description:
            "Every cell is a node. Rows feed totals; totals feed tax and the average; a threshold drives a dynamic select whose unread branch is not a dependency."
                .into(),
        cells: vec![
            cell("A1", 0, 0, CellRole::Input, "First row, column A"),
            cell("B1", 0, 1, CellRole::Input, "First row, column B"),
            cell("Row 1", 0, 2, CellRole::Result, "A1 + B1"),
            cell("A2", 1, 0, CellRole::Input, "Second row, column A"),
            cell("B2", 1, 1, CellRole::Input, "Second row, column B"),
            cell("Row 2", 1, 2, CellRole::Result, "A2 + B2"),
            cell("A3", 2, 0, CellRole::Input, "Third row, column A"),
            cell("B3", 2, 1, CellRole::Input, "Third row, column B"),
            cell("Row 3", 2, 2, CellRole::Result, "A3 + B3"),
            cell("Total A", 3, 0, CellRole::Result, "Sum of column A"),
            cell("Total B", 3, 1, CellRole::Result, "Sum of column B"),
            cell("Grand", 3, 2, CellRole::Result, "Total A + Total B"),
            cell("Tax rate", 4, 0, CellRole::Input, "Editable float"),
            cell("Tax", 4, 1, CellRole::Result, "Grand × Tax rate"),
            cell("With tax", 4, 2, CellRole::Result, "Grand + Tax"),
            cell("Average", 5, 0, CellRole::Result, "With tax / Row count"),
            cell("Min row", 5, 1, CellRole::Detail, "Minimum of Rows"),
            cell("Max row", 5, 2, CellRole::Detail, "Maximum of Rows"),
            cell("Status", 6, 0, CellRole::Result, "Dynamic select: HIGH or LOW"),
            cell("Pick", 6, 1, CellRole::Result, "Selects With tax or Grand"),
            cell("Positive", 6, 2, CellRole::Detail, "Every row is truthy"),
            cell("High threshold", 7, 0, CellRole::Input, "Switch point for Status and Pick"),
        ],
        notes: vec![
            "Changing A1 dirties Row 1, Total A, Grand, Tax, With tax, Average, High, Status and Pick. Total B and Row 2 are untouched."
                .into(),
            "High selects With tax; Grand is latent while the predicate stays true. The graph view draws latent inputs dashed."
                .into(),
            "The cache is content-addressed: returning to a previous value can be served from disk without recomputation."
                .into(),
        ],
        queries: vec![
            query("Input sum", QueryKind::Sum, &["A1", "A2", "A3", "B1", "B2", "B3"]),
            query("Rows", QueryKind::Collect, &["Row 1", "Row 2", "Row 3"]),
            query("Largest row", QueryKind::Max, &["Row 1", "Row 2", "Row 3"]),
        ],
    };
    Ok((graph, demo))
}

fn metrics() -> Result<(Graph, Demo)> {
    let mut graph = Graph::new();
    let requests = input(&mut graph, "Requests", Value::Int(120))?;
    let errors = input(&mut graph, "Errors", Value::Int(3))?;
    let cache_hits = input(&mut graph, "Cache hits", Value::Int(95))?;
    let bytes = input(&mut graph, "Bytes served", Value::Int(48_000))?;
    let budget_ms = input(&mut graph, "Latency budget", Value::Float(500.0))?;
    let error_budget = input(&mut graph, "Error budget", Value::Float(0.05))?;
    let hit_target = input(&mut graph, "Hit target", Value::Float(0.80))?;

    let error_rate = node(
        &mut graph,
        "Error rate",
        Recipe::Div,
        vec![errors, requests],
    )?;
    let hit_rate = node(
        &mut graph,
        "Hit rate",
        Recipe::Div,
        vec![cache_hits, requests],
    )?;
    let latency = node(&mut graph, "Latency", Recipe::Div, vec![bytes, requests])?;
    let healthy = node(
        &mut graph,
        "Error healthy",
        Recipe::Lt,
        vec![error_rate, error_budget],
    )?;
    let cache_ok = node(
        &mut graph,
        "Cache healthy",
        Recipe::Ge,
        vec![hit_rate, hit_target],
    )?;
    let fast = node(
        &mut graph,
        "Latency healthy",
        Recipe::Lt,
        vec![latency, budget_ms],
    )?;
    let checks = node(
        &mut graph,
        "Checks",
        Recipe::List,
        vec![healthy, cache_ok, fast],
    )?;
    let _passed = node(&mut graph, "Checks passed", Recipe::Count, vec![checks])?;
    let all_good = node(&mut graph, "All healthy", Recipe::All, vec![checks])?;
    let healthy_text = input(&mut graph, "Healthy label", Value::Str("healthy".into()))?;
    let degraded_text = input(&mut graph, "Degraded label", Value::Str("degraded".into()))?;
    let _status = node(
        &mut graph,
        "Status",
        Recipe::Select,
        vec![all_good, healthy_text, degraded_text],
    )?;
    let _headroom = node(
        &mut graph,
        "Latency headroom",
        Recipe::Sub,
        vec![budget_ms, latency],
    )?;
    let _error_floor = node(&mut graph, "Error floor", Recipe::Abs, vec![error_rate])?;

    let demo = Demo {
        id: "metrics".into(),
        title: "Service pulse".into(),
        description:
            "Rates, thresholds, booleans and a status label are all incremental nodes. The unread status branch is not observed."
                .into(),
        cells: vec![
            cell("Requests", 0, 0, CellRole::Input, "Traffic volume"),
            cell("Errors", 0, 1, CellRole::Input, "Failed requests"),
            cell("Error rate", 0, 2, CellRole::Result, "Errors / Requests"),
            cell("Cache hits", 1, 0, CellRole::Input, "Served from cache"),
            cell("Hit rate", 1, 1, CellRole::Result, "Cache hits / Requests"),
            cell("Cache healthy", 1, 2, CellRole::Result, "Hit rate ≥ target"),
            cell("Bytes served", 2, 0, CellRole::Input, "Payload volume"),
            cell("Latency", 2, 1, CellRole::Result, "Bytes / Requests"),
            cell("Latency healthy", 2, 2, CellRole::Result, "Latency < budget"),
            cell("Latency budget", 3, 0, CellRole::Input, "Editable float"),
            cell("Error budget", 3, 1, CellRole::Input, "Editable float"),
            cell("Hit target", 3, 2, CellRole::Input, "Editable float"),
            cell("Checks passed", 4, 0, CellRole::Result, "Count of checks"),
            cell("All healthy", 4, 1, CellRole::Result, "All checks truthy"),
            cell("Status", 4, 2, CellRole::Result, "Dynamic select"),
            cell("Latency headroom", 5, 0, CellRole::Detail, "Budget - latency"),
            cell("Error floor", 5, 1, CellRole::Detail, "Absolute error rate"),
            cell("Checks", 5, 2, CellRole::Detail, "List of booleans"),
        ],
        notes: vec![
            "Lowering Hit target flips Cache healthy, All healthy and Status. The graph shows the new observed branch."
                .into(),
            "Status reads only the chosen label; the other label node is not a dependency."
                .into(),
            "Queries only recompute when one of their declared inputs changes."
                .into(),
        ],
        queries: vec![
            query(
                "Checks",
                QueryKind::Count,
                &["Error healthy", "Cache healthy", "Latency healthy"],
            ),
            query("Worst error", QueryKind::Max, &["Error rate"]),
            query("Healthy flags", QueryKind::Any, &["Error healthy", "Cache healthy"]),
        ],
    };
    Ok((graph, demo))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scenarios_build_and_validate() {
        for info in scenarios() {
            let (graph, demo) = build(&info.id).unwrap();
            assert!(graph.len() >= demo.cells.len());
            assert!(graph.check_invariants().is_ok());
            for cell in &demo.cells {
                assert!(graph.get_by_label(&cell.label).is_some(), "{}", cell.label);
            }
            for query in &demo.queries {
                for input in &query.inputs {
                    assert!(graph.get_by_label(input).is_some(), "{}", input);
                }
            }
        }
    }

    #[test]
    fn unknown_scenario_is_not_found() {
        assert_eq!(build("nope").unwrap_err().kind(), ErrorKind::NotFound);
    }

    #[test]
    fn spreadsheet_builds_expected_values() {
        let (graph, _) = spreadsheet().unwrap();
        // Inputs are set immediately; computed nodes are dirty until an engine
        // rebuild, so only the input side is asserted here.
        assert_eq!(
            graph.get_by_label("A1").unwrap().value(),
            Some(&Value::Int(12))
        );
        assert_eq!(
            graph.get_by_label("Tax rate").unwrap().value(),
            Some(&Value::Float(0.08))
        );
        assert!(graph.get_by_label("Grand").unwrap().value().is_none());
    }
}
