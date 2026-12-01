//! Translation between Weave's typed model and the Studio JSON protocol.
//!
//! All request parsing is strict and bounded. Values may be scalars, arrays or
//! `{"$blob":"hex"}` objects; null is deliberately not a Weave value.

use crate::json::Json;
use crate::session::Studio;
use weave_core::error::{limit, Error, ErrorKind, Result};
use weave_core::limits::{MAX_BLOB_LEN, MAX_LIST_LEN, MAX_STRING_LEN};
use weave_core::{NodeId, NodeRef, Recipe, Transaction, TxOp, Value};
use weave_query::{ChangeEvent, QueryKind};
use weave_sched::{CommitKind, CommitReport, CommitSummary};

/// Serialize an error for an API response.
pub fn error_json(error: &Error) -> Json {
    let path = Json::array(error.path().iter().map(|id| Json::from(id.get() as i64)));
    Json::object([(
        "error",
        Json::object([
            ("kind", Json::from(error.kind().as_str())),
            ("message", Json::from(error.message())),
            (
                "node",
                error
                    .node()
                    .map(|id| Json::from(id.get() as i64))
                    .unwrap_or(Json::Null),
            ),
            ("path", path),
        ]),
    )])
}

/// Serialize any value.
pub fn value_to_json(value: &Value) -> Json {
    match value {
        Value::Int(value) => Json::Int(*value),
        Value::Float(value) => Json::Float(*value),
        Value::Bool(value) => Json::Bool(*value),
        Value::Str(value) => Json::Str(value.clone()),
        Value::Blob(bytes) => Json::object([(
            "$blob",
            Json::Str(bytes.iter().map(|byte| format!("{byte:02x}")).collect()),
        )]),
        Value::List(items) => Json::Array(items.iter().map(value_to_json).collect()),
    }
}

/// Parse a value from the API representation.
pub fn value_from_json(json: &Json) -> Result<Value> {
    fn convert(json: &Json, depth: usize) -> Result<Value> {
        if depth > weave_core::limits::MAX_VALUE_DEPTH + 1 {
            return Err(limit("value nesting", weave_core::limits::MAX_VALUE_DEPTH));
        }
        let value = match json {
            Json::Null => {
                return Err(Error::new(
                    ErrorKind::InvalidValue,
                    "null is not a Weave value",
                ))
            }
            Json::Bool(value) => Value::Bool(*value),
            Json::Int(value) => Value::Int(*value),
            Json::Float(value) => {
                if !value.is_finite() {
                    return Err(Error::new(
                        ErrorKind::InvalidValue,
                        "float values must be finite",
                    ));
                }
                Value::Float(*value)
            }
            Json::Str(value) => {
                if value.len() > MAX_STRING_LEN {
                    return Err(limit("string bytes", MAX_STRING_LEN));
                }
                Value::Str(value.clone())
            }
            Json::Array(items) => {
                if items.len() > MAX_LIST_LEN {
                    return Err(limit("list items", MAX_LIST_LEN));
                }
                let mut values = Vec::with_capacity(items.len());
                for item in items {
                    values.push(convert(item, depth + 1)?);
                }
                Value::List(values)
            }
            Json::Object(map) => {
                if map.len() == 1 {
                    if let Some(Json::Str(hex)) = map.get("$blob") {
                        return Ok(Value::Blob(parse_hex(hex)?));
                    }
                }
                return Err(Error::new(
                    ErrorKind::InvalidValue,
                    "objects are only accepted as {\"$blob\":\"hex\"}",
                ));
            }
        };
        value.validate()?;
        Ok(value)
    }
    convert(json, 0)
}

fn parse_hex(text: &str) -> Result<Vec<u8>> {
    if text.len() % 2 != 0 {
        return Err(Error::new(
            ErrorKind::InvalidValue,
            "blob hex must have an even number of digits",
        ));
    }
    if text.len() / 2 > MAX_BLOB_LEN {
        return Err(limit("blob bytes", MAX_BLOB_LEN));
    }
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2);
    for pair in bytes.chunks_exact(2) {
        let high = hex_digit(pair[0])?;
        let low = hex_digit(pair[1])?;
        out.push((high << 4) | low);
    }
    Ok(out)
}

fn hex_digit(byte: u8) -> Result<u8> {
    match byte {
        b'0'..=b'9' => Ok(byte - b'0'),
        b'a'..=b'f' => Ok(byte - b'a' + 10),
        b'A'..=b'F' => Ok(byte - b'A' + 10),
        _ => Err(Error::new(
            ErrorKind::InvalidValue,
            "invalid hex digit in blob",
        )),
    }
}

fn node_ref(json: &Json) -> Result<NodeRef> {
    match json {
        Json::Int(raw) if *raw >= 0 => Ok(NodeRef::Id(NodeId::from_raw(*raw as u64))),
        Json::Str(label) => {
            if label.is_empty() || label.len() > weave_core::limits::MAX_LABEL_LEN {
                return Err(Error::new(
                    ErrorKind::InvalidValue,
                    "node label is empty or too long",
                ));
            }
            Ok(NodeRef::Label(label.clone()))
        }
        _ => Err(Error::new(
            ErrorKind::InvalidValue,
            "node must be an integer id or a string label",
        )),
    }
}

fn inputs(json: Option<&Json>) -> Result<Vec<NodeRef>> {
    match json {
        None => Ok(Vec::new()),
        Some(Json::Array(items)) => {
            if items.len() > weave_core::limits::MAX_INPUTS {
                return Err(limit("node inputs", weave_core::limits::MAX_INPUTS));
            }
            items.iter().map(node_ref).collect()
        }
        Some(_) => Err(Error::new(
            ErrorKind::InvalidValue,
            "inputs must be an array",
        )),
    }
}

fn recipe(json: &Json) -> Result<Recipe> {
    let text = json
        .as_str()
        .ok_or_else(|| Error::new(ErrorKind::InvalidValue, "recipe must be a string"))?;
    Recipe::parse(text)
        .ok_or_else(|| Error::new(ErrorKind::InvalidValue, format!("unknown recipe `{text}`")))
}

fn required<'a>(json: &'a Json, key: &str) -> Result<&'a Json> {
    json.get(key)
        .ok_or_else(|| Error::new(ErrorKind::InvalidValue, format!("missing field `{key}`")))
}

/// Parse a transaction request.
pub fn parse_transaction(json: &Json) -> Result<Transaction> {
    let ops = required(json, "ops")?
        .as_array()
        .ok_or_else(|| Error::new(ErrorKind::InvalidValue, "`ops` must be an array"))?;
    let mut transaction = Transaction::new();
    for op in ops {
        let kind = required(op, "op")?
            .as_str()
            .ok_or_else(|| Error::new(ErrorKind::InvalidValue, "`op` must be a string"))?;
        let parsed = match kind {
            "set_value" => TxOp::SetValue {
                node: node_ref(required(op, "node")?)?,
                value: value_from_json(required(op, "value")?)?,
            },
            "add" => TxOp::Add {
                label: required(op, "label")?
                    .as_str()
                    .ok_or_else(|| Error::new(ErrorKind::InvalidValue, "`label` must be a string"))?
                    .to_string(),
                recipe: recipe(required(op, "recipe")?)?,
                inputs: inputs(op.get("inputs"))?,
            },
            "set_inputs" => TxOp::SetInputs {
                node: node_ref(required(op, "node")?)?,
                inputs: inputs(Some(required(op, "inputs")?))?,
            },
            "set_recipe" => TxOp::SetRecipe {
                node: node_ref(required(op, "node")?)?,
                recipe: recipe(required(op, "recipe")?)?,
            },
            "rename" => TxOp::Rename {
                node: node_ref(required(op, "node")?)?,
                label: required(op, "label")?
                    .as_str()
                    .ok_or_else(|| Error::new(ErrorKind::InvalidValue, "`label` must be a string"))?
                    .to_string(),
            },
            "remove" => TxOp::Remove {
                node: node_ref(required(op, "node")?)?,
            },
            other => {
                return Err(Error::new(
                    ErrorKind::Unsupported,
                    format!("unknown transaction op `{other}`"),
                ))
            }
        };
        transaction.push(parsed)?;
    }
    Ok(transaction)
}

/// Parse `{scenario:"id"}`.
pub fn parse_scenario(json: &Json) -> Result<String> {
    let scenario = required(json, "scenario")?
        .as_str()
        .ok_or_else(|| Error::new(ErrorKind::InvalidValue, "`scenario` must be a string"))?;
    if scenario.len() > 64 {
        return Err(limit("scenario name", 64));
    }
    Ok(scenario.to_string())
}

/// Parse a query creation request and resolve inputs.
pub fn parse_query(json: &Json, studio: &Studio) -> Result<(String, QueryKind, Vec<NodeId>)> {
    let name = required(json, "name")?
        .as_str()
        .ok_or_else(|| Error::new(ErrorKind::InvalidValue, "`name` must be a string"))?;
    let kind = required(json, "kind")?
        .as_str()
        .and_then(QueryKind::parse)
        .ok_or_else(|| Error::new(ErrorKind::InvalidValue, "unknown query kind"))?;
    let list = required(json, "inputs")?
        .as_array()
        .ok_or_else(|| Error::new(ErrorKind::InvalidValue, "`inputs` must be an array"))?;
    if list.is_empty() || list.len() > weave_core::limits::MAX_INPUTS {
        return Err(limit("query inputs", weave_core::limits::MAX_INPUTS));
    }
    let mut resolved = Vec::with_capacity(list.len());
    for item in list {
        let reference = node_ref(item)?;
        resolved.push(reference.resolve(studio.engine().graph())?);
    }
    Ok((name.to_string(), kind, resolved))
}

/// Parse `{id:n}` for query deletion.
pub fn parse_query_id(json: &Json) -> Result<u64> {
    let id = required(json, "id")?
        .as_i64()
        .ok_or_else(|| Error::new(ErrorKind::InvalidValue, "`id` must be an integer"))?;
    if id < 0 {
        return Err(Error::new(
            ErrorKind::InvalidValue,
            "`id` must be non-negative",
        ));
    }
    Ok(id as u64)
}

fn ids(nodes: &[NodeId]) -> Json {
    Json::Array(nodes.iter().map(|id| Json::from(id.get() as i64)).collect())
}

fn optional_ids(nodes: &[NodeId]) -> Json {
    ids(nodes)
}

/// Serialize a full commit report.
pub fn report_json(report: &CommitReport) -> Json {
    Json::object([
        ("seq", Json::from(report.seq)),
        ("kind", Json::from(report.kind.as_str())),
        ("ops", Json::from(report.ops)),
        ("added", ids(&report.added)),
        ("removed", ids(&report.removed)),
        ("renamed", ids(&report.renamed)),
        ("roots", ids(&report.roots)),
        ("dirty", ids(&report.dirty)),
        ("order", ids(&report.order)),
        ("recomputed", ids(&report.recomputed)),
        ("cache_hits", ids(&report.cache_hits)),
        ("unchanged", ids(&report.unchanged)),
        (
            "changes",
            Json::Array(
                report
                    .changes
                    .iter()
                    .map(|change| {
                        Json::object([
                            ("node", Json::from(change.node.get() as i64)),
                            ("label", Json::from(change.label.as_str())),
                            (
                                "old",
                                change.old.as_ref().map(value_to_json).unwrap_or(Json::Null),
                            ),
                            (
                                "new",
                                change.new.as_ref().map(value_to_json).unwrap_or(Json::Null),
                            ),
                            ("old_revision", Json::from(change.old_revision)),
                            ("new_revision", Json::from(change.new_revision)),
                        ])
                    })
                    .collect(),
            ),
        ),
        ("trace", Json::from(report.trace.to_hex())),
        ("trace_short", Json::from(report.trace.short())),
        ("elapsed_micros", Json::from(report.elapsed_micros)),
        ("cache_enabled", Json::from(report.cache_enabled)),
        ("changed_count", Json::from(report.changed_count())),
        ("touched_count", Json::from(report.touched_count())),
    ])
}

fn summary_json(summary: &CommitSummary) -> Json {
    Json::object([
        ("seq", Json::from(summary.seq)),
        ("kind", Json::from(summary.kind.as_str())),
        ("ops", Json::from(summary.ops)),
        ("added", Json::from(summary.added)),
        ("removed", Json::from(summary.removed)),
        ("dirty", Json::from(summary.dirty)),
        ("recomputed", Json::from(summary.recomputed)),
        ("cache_hits", Json::from(summary.cache_hits)),
        ("changed", Json::from(summary.changed)),
        ("trace", Json::from(summary.trace.to_hex())),
        ("trace_short", Json::from(summary.trace.short())),
        ("elapsed_micros", Json::from(summary.elapsed_micros)),
    ])
}

/// Serialize one SSE change event.
pub fn event_json(event: &ChangeEvent) -> Json {
    Json::object([
        ("type", Json::from("change")),
        ("seq", Json::from(event.seq)),
        ("tx_seq", Json::from(event.tx_seq)),
        ("node", Json::from(event.node.get() as i64)),
        ("label", Json::from(event.label.as_str())),
        (
            "old",
            event.old.as_ref().map(value_to_json).unwrap_or(Json::Null),
        ),
        (
            "new",
            event.new.as_ref().map(value_to_json).unwrap_or(Json::Null),
        ),
        ("revision", Json::from(event.revision)),
    ])
}

fn demo_json(studio: &Studio) -> Json {
    let demo = studio.demo();
    Json::object([
        ("id", Json::from(demo.id.as_str())),
        ("title", Json::from(demo.title.as_str())),
        ("description", Json::from(demo.description.as_str())),
        (
            "cells",
            Json::Array(
                demo.cells
                    .iter()
                    .map(|cell| {
                        Json::object([
                            ("label", Json::from(cell.label.as_str())),
                            ("row", Json::from(cell.row as usize)),
                            ("col", Json::from(cell.col as usize)),
                            ("role", Json::from(cell.role.as_str())),
                            ("hint", Json::from(cell.hint.as_str())),
                        ])
                    })
                    .collect(),
            ),
        ),
        (
            "notes",
            Json::Array(
                demo.notes
                    .iter()
                    .map(|note| Json::from(note.as_str()))
                    .collect(),
            ),
        ),
    ])
}

fn scenarios_json() -> Json {
    Json::Array(
        crate::demo::scenarios()
            .into_iter()
            .map(|scenario| {
                Json::object([
                    ("id", Json::from(scenario.id)),
                    ("title", Json::from(scenario.title)),
                    ("description", Json::from(scenario.description)),
                ])
            })
            .collect(),
    )
}

fn query_json(query: &weave_query::LiveQuery) -> Json {
    Json::object([
        ("id", Json::from(query.id())),
        ("name", Json::from(query.name())),
        ("kind", Json::from(query.kind().name())),
        ("inputs", ids(query.inputs())),
        (
            "value",
            query.value().map(value_to_json).unwrap_or(Json::Null),
        ),
        ("error", query.error().map(Json::from).unwrap_or(Json::Null)),
        ("version", Json::from(query.version())),
        ("recomputations", Json::from(query.recomputations())),
        ("last_updated_seq", Json::from(query.last_updated_seq())),
    ])
}

fn cache_json(studio: &Studio) -> Json {
    match studio.engine().cache_stats() {
        None => Json::object([
            ("enabled", Json::from(false)),
            (
                "notice",
                studio.cache_notice().map(Json::from).unwrap_or(Json::Null),
            ),
        ]),
        Some(stats) => {
            let entries = studio
                .engine()
                .cache_entries()
                .unwrap_or_default()
                .into_iter()
                .map(|entry| {
                    Json::object([
                        ("key", Json::from(entry.key.to_hex())),
                        ("short", Json::from(entry.key.short())),
                        ("bytes", Json::from(entry.bytes)),
                        ("last_used", Json::from(entry.last_used)),
                    ])
                })
                .collect();
            Json::object([
                ("enabled", Json::from(true)),
                (
                    "persistent",
                    Json::from(studio.engine().cache_is_persistent()),
                ),
                (
                    "notice",
                    studio.cache_notice().map(Json::from).unwrap_or(Json::Null),
                ),
                (
                    "stats",
                    Json::object([
                        ("hits", Json::from(stats.hits)),
                        ("misses", Json::from(stats.misses)),
                        ("corrupt", Json::from(stats.corrupt)),
                        ("puts", Json::from(stats.puts)),
                        ("evictions", Json::from(stats.evictions)),
                        ("io_errors", Json::from(stats.io_errors)),
                        ("rejected", Json::from(stats.rejected)),
                        ("entries", Json::from(stats.entries)),
                        ("bytes", Json::from(stats.bytes)),
                    ]),
                ),
                ("entries", Json::Array(entries)),
            ])
        }
    }
}

fn engine_stats_json(studio: &Studio) -> Json {
    let stats = studio.engine().stats();
    Json::object([
        ("generation", Json::from(studio.engine().generation())),
        ("commits", Json::from(stats.commits)),
        ("rebuilds", Json::from(stats.rebuilds)),
        ("failures", Json::from(stats.failures)),
        ("tx_ops", Json::from(stats.tx_ops)),
        ("node_evaluations", Json::from(stats.node_evaluations)),
        ("cache_hits", Json::from(stats.cache_hits)),
        ("changed_nodes", Json::from(stats.changed_nodes)),
        ("uptime_ms", Json::from(studio.uptime_ms())),
    ])
}

/// Serialize the complete Studio state.
pub fn state_json(studio: &Studio) -> Json {
    let graph = studio.engine().graph();
    let nodes: Vec<Json> = graph
        .iter()
        .map(|node| {
            Json::object([
                ("id", Json::from(node.id().get() as i64)),
                ("label", Json::from(node.label())),
                ("recipe", Json::from(node.recipe().name())),
                ("inputs", ids(node.inputs())),
                ("deps", ids(node.deps())),
                (
                    "value",
                    node.value().map(value_to_json).unwrap_or(Json::Null),
                ),
                ("state", Json::from(node.state().as_str())),
                ("revision", Json::from(node.revision())),
                ("evaluations", Json::from(node.evaluations())),
            ])
        })
        .collect();
    let mut edges = Vec::new();
    for node in graph.iter() {
        for input in node.inputs() {
            let observed = node.deps().contains(input);
            edges.push(Json::object([
                ("from", Json::from(input.get() as i64)),
                ("to", Json::from(node.id().get() as i64)),
                (
                    "kind",
                    Json::from(if observed { "observed" } else { "latent" }),
                ),
            ]));
        }
    }
    let history: Vec<Json> = studio.engine().history().iter().map(summary_json).collect();
    let queries: Vec<Json> = studio
        .queries()
        .list()
        .into_iter()
        .map(query_json)
        .collect();
    Json::object([
        ("scenario", demo_json(studio)),
        ("scenarios", scenarios_json()),
        (
            "graph",
            Json::object([
                ("nodes", Json::Array(nodes)),
                ("edges", Json::Array(edges)),
                ("node_count", Json::from(graph.len())),
                ("edge_count", Json::from(graph.edge_count())),
                ("value_bytes", Json::from(graph.value_bytes())),
            ]),
        ),
        ("stats", engine_stats_json(studio)),
        ("cache", cache_json(studio)),
        ("queries", Json::Array(queries)),
        (
            "last_report",
            studio
                .engine()
                .last_report()
                .map(report_json)
                .unwrap_or(Json::Null),
        ),
        ("history", Json::Array(history)),
        (
            "server",
            Json::object([
                ("version", Json::from(weave_core::CORE_VERSION)),
                ("engine", Json::from("weave-sched")),
                ("uptime_ms", Json::from(studio.uptime_ms())),
            ]),
        ),
    ])
}

/// Serialize a health response.
pub fn health_json(studio: &Studio) -> Json {
    Json::object([
        ("ok", Json::from(true)),
        ("version", Json::from(weave_core::CORE_VERSION)),
        ("scenario", Json::from(studio.demo().id.as_str())),
        ("nodes", Json::from(studio.engine().graph().len())),
        ("generation", Json::from(studio.engine().generation())),
        ("uptime_ms", Json::from(studio.uptime_ms())),
        ("cache", Json::from(studio.engine().cache_stats().is_some())),
    ])
}

/// Serialize scenario list only (used by the reset response).
pub fn scenarios_only() -> Json {
    scenarios_json()
}

/// Report kind name helper for tests and clients.
pub fn kind_name(kind: CommitKind) -> &'static str {
    kind.as_str()
}

/// Reserved for clients that want to render ids without the full state.
pub fn id_list(nodes: &[NodeId]) -> Json {
    optional_ids(nodes)
}

/// Render the current graph as Graphviz DOT.
///
/// Observed edges are solid; declared-but-unobserved (latent) edges are dashed.
/// Labels and previews are escaped for DOT, and the output is bounded by the
/// graph's own limits.
pub fn dot(studio: &Studio) -> String {
    let graph = studio.engine().graph();
    let mut out = String::new();
    out.push_str("digraph weave {\n");
    out.push_str("  rankdir=LR;\n");
    out.push_str("  graph [bgcolor=\"transparent\", fontname=\"monospace\"];\n");
    out.push_str("  node [shape=box, style=\"rounded,filled\", fillcolor=\"#151b21\", color=\"#37434c\", fontcolor=\"#e9e5da\", fontname=\"monospace\", fontsize=10];\n");
    out.push_str("  edge [color=\"#4f6b68\", fontname=\"monospace\", fontsize=8];\n");
    for node in graph.iter() {
        let value = node
            .value()
            .map(|value| value.preview(40))
            .unwrap_or_else(|| "unset".into());
        let label = format!("{}\n{}\n{}", node.label(), node.recipe().name(), value);
        out.push_str(&format!(
            "  n{} [label=\"{}\", fillcolor=\"{}\"];\n",
            node.id().get(),
            dot_escape(&label),
            if node.recipe().is_input() {
                "#121a20"
            } else {
                "#121b19"
            }
        ));
    }
    for node in graph.iter() {
        for input in node.inputs() {
            let observed = node.deps().contains(input);
            out.push_str(&format!(
                "  n{} -> n{} [{}{}];\n",
                input.get(),
                node.id().get(),
                if observed {
                    "color=\"#4f6b68\""
                } else {
                    "color=\"#53616a\", style=dashed"
                },
                if observed { "" } else { ", label=\"latent\"" }
            ));
        }
    }
    out.push_str("}\n");
    out
}

fn dot_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => {}
            ch if ch.is_control() => out.push(' '),
            ch => out.push(ch),
        }
    }
    out
}

#[cfg(test)]
mod dot_tests {
    use super::*;
    use crate::session::StudioConfig;

    #[test]
    fn dot_export_contains_nodes_edges_and_latent_style() {
        let studio = Studio::new(StudioConfig::memory()).unwrap();
        let dot = dot(&studio);
        assert!(dot.starts_with("digraph weave {"));
        assert!(dot.contains("Grand\\nadd"));
        assert!(dot.contains("style=dashed"));
        assert!(dot.contains("->"));
        assert!(dot.ends_with("}\n"));
        assert!(dot.len() < 2_000_000);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::json::parse;
    use crate::session::StudioConfig;

    fn studio() -> Studio {
        Studio::new(StudioConfig::memory()).unwrap()
    }

    #[test]
    fn values_roundtrip() {
        for value in [
            Value::Int(-7),
            Value::Float(2.5),
            Value::Bool(false),
            Value::Str("héllo".into()),
            Value::Blob(vec![0, 15, 255]),
            Value::List(vec![Value::Int(1), Value::Str("x".into())]),
        ] {
            let json = value_to_json(&value);
            let text = json.to_string();
            let parsed = parse(text.as_bytes()).unwrap();
            assert_eq!(value_from_json(&parsed).unwrap(), value);
        }
    }

    #[test]
    fn rejects_null_and_objects() {
        assert!(value_from_json(&parse(b"null").unwrap()).is_err());
        assert!(value_from_json(&parse(br#"{"x":1}"#).unwrap()).is_err());
        assert!(value_from_json(&parse(br#"{"$blob":"zz"}"#).unwrap()).is_err());
        assert!(value_from_json(&parse(br#"{"$blob":"0"}"#).unwrap()).is_err());
    }

    #[test]
    fn parses_value_transaction() {
        let json = parse(
            br#"{"ops":[{"op":"set_value","node":"A1","value":21},{"op":"add","label":"Extra","recipe":"mul","inputs":["A1","A1"]}]}"#,
        )
        .unwrap();
        let tx = parse_transaction(&json).unwrap();
        assert_eq!(tx.len(), 2);
        assert!(matches!(tx.ops()[0], TxOp::SetValue { .. }));
    }

    #[test]
    fn unknown_ops_and_recipes_rejected() {
        let json = parse(br#"{"ops":[{"op":"explode"}]}"#).unwrap();
        assert_eq!(
            parse_transaction(&json).unwrap_err().kind(),
            ErrorKind::Unsupported
        );
        let json = parse(br#"{"ops":[{"op":"add","label":"X","recipe":"wat"}]}"#).unwrap();
        assert_eq!(
            parse_transaction(&json).unwrap_err().kind(),
            ErrorKind::InvalidValue
        );
    }

    #[test]
    fn transaction_missing_fields_rejected() {
        for text in [
            br#"{}"#.as_slice(),
            br#"{"ops":{}}"#,
            br#"{"ops":[{"op":"set_value"}]}"#,
            br#"{"ops":[{"op":"add","label":"X"}]}"#,
            br#"{"ops":[{"op":"rename","node":1}]}"#,
        ] {
            let json = parse(text).unwrap();
            assert!(parse_transaction(&json).is_err(), "{text:?}");
        }
    }

    #[test]
    fn query_request_parses_to_ids() {
        let studio = studio();
        let json = parse(br#"{"name":"Test","kind":"sum","inputs":["A1","A2"]}"#).unwrap();
        let (name, kind, inputs) = parse_query(&json, &studio).unwrap();
        assert_eq!(name, "Test");
        assert_eq!(kind, QueryKind::Sum);
        assert_eq!(inputs.len(), 2);
        assert!(parse_query(
            &parse(br#"{"name":"Bad","kind":"nope","inputs":["A1"]}"#).unwrap(),
            &studio
        )
        .is_err());
    }

    #[test]
    fn state_has_everything_the_ui_needs() {
        let studio = studio();
        let state = state_json(&studio);
        assert_eq!(
            state.get("scenario").unwrap().get("id").unwrap().as_str(),
            Some("spreadsheet")
        );
        let graph = state.get("graph").unwrap();
        assert!(graph.get("nodes").unwrap().as_array().unwrap().len() > 10);
        assert!(!graph.get("edges").unwrap().as_array().unwrap().is_empty());
        assert_eq!(state.get("queries").unwrap().as_array().unwrap().len(), 3);
        assert!(state.get("last_report").is_some());
        assert!(state.get("cache").unwrap().get("stats").is_some());
        assert!(state.get("scenarios").unwrap().as_array().unwrap().len() >= 2);
        // Serialized state must itself parse.
        let encoded = state.to_string();
        assert!(parse(encoded.as_bytes()).is_ok());
    }

    #[test]
    fn report_serialization_contains_trace() {
        let studio = studio();
        let report = studio.engine().last_report().unwrap();
        let json = report_json(report);
        assert_eq!(json.get("kind").unwrap().as_str(), Some("rebuild"));
        assert!(json.get("trace").unwrap().as_str().unwrap().len() == 64);
        assert!(json.get("changes").unwrap().as_array().is_some());
    }

    #[test]
    fn error_json_is_structured() {
        let error = Error::new(ErrorKind::Cycle, "loop").at(NodeId::from_raw(3));
        let json = error_json(&error);
        let err = json.get("error").unwrap();
        assert_eq!(err.get("kind").unwrap().as_str(), Some("cycle"));
        assert_eq!(err.get("node").unwrap().as_i64(), Some(3));
    }

    #[test]
    fn scenario_parser_is_bounded() {
        assert_eq!(
            parse_scenario(&parse(br#"{"scenario":"metrics"}"#).unwrap()).unwrap(),
            "metrics"
        );
        assert!(parse_scenario(&parse(br#"{"scenario":123}"#).unwrap()).is_err());
        assert!(parse_scenario(&parse(br#"{}"#).unwrap()).is_err());
    }
}
