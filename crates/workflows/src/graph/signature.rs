//! The fingerprint of a graph. A checkpoint fits only a graph with the same one.

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{Edge, EdgeGroup, EdgeGroupKind, Selection, WorkflowGraph};
use crate::Executor;

impl WorkflowGraph {
    /// The facts that decide if a checkpoint fits. Random ids are not a part of them.
    #[must_use]
    pub fn signature(&self) -> Value {
        let executors: serde_json::Map<String, Value> = self
            .executors()
            .iter()
            .map(|executor| (executor.id().to_owned(), executor_signature(executor)))
            .collect();
        let mut groups: Vec<Value> = self.groups().iter().map(group_signature).collect();
        groups.sort_by_cached_key(canonical);
        json!({"start_executor": self.start_id(), "executors": executors, "edge_groups": groups})
    }

    /// The fingerprint of [`WorkflowGraph::signature`]. It is the same in each process.
    #[must_use]
    pub fn signature_hash(&self) -> String {
        sha256(&canonical(&self.signature()))
    }
}

fn executor_signature(executor: &Executor) -> Value {
    match executor.workflow() {
        Some(inner) => {
            json!({"type": executor.kind(), "sub_workflow": inner.graph().signature()})
        }
        None => executor.kind().into(),
    }
}

fn group_signature(group: &EdgeGroup) -> Value {
    let mut edges: Vec<(&str, &str, Option<&str>)> = group
        .edges()
        .iter()
        .map(|edge: &Edge| {
            let condition = edge.condition().map(super::Condition::name);
            (edge.source_id(), edge.target_id(), condition)
        })
        .collect();
    edges.sort_unstable();
    let edges: Vec<Value> = edges
        .into_iter()
        .map(|(source, target, condition)| {
            json!({"source": source, "target": target, "condition": condition})
        })
        .collect();
    let mut sources = group.source_ids();
    // The handler of a join gets one list in this order.
    if !matches!(group.kind(), EdgeGroupKind::FanIn) {
        sources.sort_unstable();
    }
    let mut targets = group.target_ids();
    // A selection can choose a target by its place.
    if !matches!(group.kind(), EdgeGroupKind::FanOut(Some(_))) {
        targets.sort_unstable();
    }
    let choice = match group.kind() {
        EdgeGroupKind::FanOut(selection) => selection.as_ref().map(Selection::name).into(),
        // The order of the branches decides, so it is a part of the graph.
        EdgeGroupKind::Switch(_) => group.to_json().get("cases").cloned().unwrap_or_default(),
        _ => Value::Null,
    };
    json!({
        "group_type": group.kind_name(),
        "sources": sources,
        "targets": targets,
        "edges": edges,
        "selection_func": choice,
    })
}

/// JSON with sorted keys and without blanks. The order of keys in a map can depend on a feature of `serde_json`.
pub(crate) fn canonical(value: &Value) -> String {
    match value {
        Value::Object(fields) => {
            let mut fields: Vec<(&String, &Value)> = fields.iter().collect();
            fields.sort_unstable_by_key(|(key, _)| *key);
            let fields: Vec<String> = fields
                .into_iter()
                .map(|(key, value)| format!("{}:{}", Value::from(key.as_str()), canonical(value)))
                .collect();
            format!("{{{}}}", fields.join(","))
        }
        Value::Array(items) => {
            let items: Vec<String> = items.iter().map(canonical).collect();
            format!("[{}]", items.join(","))
        }
        single => single.to_string(),
    }
}

/// The SHA-256 of a text, in hexadecimal digits.
pub(crate) fn sha256(text: &str) -> String {
    use std::fmt::Write as _;
    let mut hex = String::with_capacity(64);
    for byte in Sha256::digest(text.as_bytes()) {
        // Writing to a `String` cannot fail.
        let _ = write!(hex, "{byte:02x}");
    }
    hex
}
