//! The part of a result that is for the program and not for the model.

use std::io;

use agent_framework_core::types::JsonMap;
use serde::Serialize;
use serde_json::{Value, json};

/// The key of the whole result in the properties of the function result.
pub const HOST_PAYLOAD: &str = "_mcp_tool_result_host_payload";

/// The key of the security label of the server. It is kept also when the whole result is too large.
pub const SECURITY_META: &str = "_mcp_tool_result_security_meta";

/// The most bytes of a security label.
const MAX_LABEL_BYTES: usize = 4096;

/// Counts bytes and ends with an error at the limit. So a large value is not copied only to measure it.
struct Counter {
    left: usize,
}

impl io::Write for Counter {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        match self.left.checked_sub(bytes.len()) {
            Some(left) => {
                self.left = left;
                Ok(bytes.len())
            }
            None => Err(io::Error::other("the value is larger than the limit")),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// True when the JSON of the value has at most this many bytes.
fn fits(value: &impl Serialize, limit: Option<usize>) -> bool {
    limit.is_none_or(|left| serde_json::to_writer(Counter { left }, value).is_ok())
}

/// Takes what the program gets from a result, as properties of the function result. A `_meta` that is too large is removed from the
/// result.
pub(crate) fn take_host_properties(result: &mut JsonMap, limit: Option<usize>) -> JsonMap {
    let mut properties = JsonMap::new();
    if let Some(label) = security_label(result) {
        properties.insert(SECURITY_META.into(), label);
    }
    if let Some(meta) = result.get("_meta").and_then(Value::as_object) {
        if fits(meta, limit) {
            properties.insert("_meta".into(), Value::Object(meta.clone()));
        } else {
            tracing::warn!(
                limit,
                "the _meta of an MCP result is too large and is left out"
            );
            result.remove("_meta");
            // The whole result is even larger.
            return properties;
        }
    }
    if fits(result, limit) {
        properties.insert(HOST_PAYLOAD.into(), Value::Object(result.clone()));
    } else {
        tracing::warn!(
            limit,
            "an MCP result is too large for the program and is given only to the model"
        );
    }
    properties
}

/// The label of the server. When it cannot be kept, the mark says so: a check must then refuse and not think that there is none.
fn security_label(result: &JsonMap) -> Option<Value> {
    let label = json!({ "ifc": result.get("_meta")?.get("ifc")? });
    if fits(&label, Some(MAX_LABEL_BYTES)) {
        return Some(json!({ "retained": true, "meta": label }));
    }
    tracing::warn!("the security label of an MCP result is too large");
    Some(json!({ "retained": false }))
}
