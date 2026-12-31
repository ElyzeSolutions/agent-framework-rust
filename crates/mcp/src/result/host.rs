//! The part of a result that is for the program and not for the model.

use std::io;

use agent_framework_core::types::JsonMap;
use serde::Serialize;
use serde_json::{Value, json};

use super::budget::Budget;

/// The key of the whole result in the properties of the function result.
pub const HOST_PAYLOAD: &str = "_mcp_tool_result_host_payload";

/// The key of the security label of the server. It is kept also when the whole result is too large.
pub const SECURITY_META: &str = "_mcp_tool_result_security_meta";

/// The most bytes of a security label.
const MAX_LABEL_BYTES: usize = 4096;

/// Counts bytes and ends with an error at the limit. So a large value is not copied only to measure it.
struct Counter {
    size: usize,
    limit: usize,
}

impl io::Write for Counter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        self.size = self.size.saturating_add(bytes.len());
        if self.size > self.limit {
            return Err(io::Error::other("the value is larger than the limit"));
        }
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// The bytes of the value as JSON, when it has at most this many.
pub(crate) fn size_within(value: &impl Serialize, limit: usize) -> Option<usize> {
    let mut counter = Counter { size: 0, limit };
    serde_json::to_writer(&mut counter, value).ok()?;
    Some(counter.size)
}

/// True when the value may stay. Its bytes then count for the run.
fn is_kept(value: &impl Serialize, limit: Option<usize>, budget: &Budget) -> bool {
    match budget.left(limit) {
        None => true,
        Some(left) => size_within(value, left).is_some_and(|size| budget.take(size, limit)),
    }
}

/// Takes what the program gets from a result, as properties of the function result. A `_meta` that is too large is removed from the
/// result.
pub(crate) fn take_host_properties(
    result: &mut JsonMap,
    limit: Option<usize>,
    budget: &Budget,
) -> JsonMap {
    let mut properties = JsonMap::new();
    if let Some(label) = label_of(result) {
        properties.insert(SECURITY_META.into(), label);
    }
    if let Some(meta) = result.get("_meta").and_then(Value::as_object) {
        if is_kept(meta, limit, budget) {
            properties.insert("_meta".into(), Value::Object(meta.clone()));
        } else {
            tracing::warn!(
                limit,
                "the _meta of an MCP result is too large for the program, alone or with the other results of the run"
            );
            result.remove("_meta");
            // The whole result is even larger.
            return properties;
        }
    }
    if is_kept(result, limit, budget) {
        properties.insert(HOST_PAYLOAD.into(), Value::Object(result.clone()));
    } else {
        tracing::warn!(
            limit,
            "an MCP result is too large for the program, alone or with the other results of the run. Only the model gets it"
        );
    }
    properties
}

/// The security label of the server. When it cannot be kept, the mark says so: a check must then refuse and not think that there is none.
pub(crate) fn label_of(result: &JsonMap) -> Option<Value> {
    let label = json!({ "ifc": result.get("_meta")?.get("ifc")? });
    if size_within(&label, MAX_LABEL_BYTES).is_some() {
        return Some(json!({ "retained": true, "meta": label }));
    }
    tracing::warn!("the security label of an MCP result is too large");
    Some(json!({ "retained": false }))
}
