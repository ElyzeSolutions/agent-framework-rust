//! Checks arguments before a tool runs.

use agent_framework_types::JsonMap;
use serde_json::Value;

use super::{ArgumentError, ToolError, ToolSpec};

/// Checks the top level of the arguments: names that are required, and names that the schema does not know.
pub(super) fn check(spec: &ToolSpec, arguments: JsonMap) -> Result<JsonMap, ToolError> {
    let required = spec.parameters.get("required").and_then(Value::as_array);
    let mut missing: Vec<_> = required
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|name| !arguments.contains_key(*name))
        .collect();
    missing.sort_unstable();
    if let Some(first) = missing.first() {
        let detail = format!(
            "Missing required argument(s) for '{}': {}",
            spec.name,
            missing.join(", ")
        );
        return Err(ArgumentError::new(*first, "is required", detail).into());
    }
    let properties = spec.parameters.get("properties").and_then(Value::as_object);
    let is_closed = spec.parameters.get("additionalProperties") == Some(&Value::Bool(false));
    let is_unknown = |name: &&String| properties.is_none_or(|known| !known.contains_key(*name));
    let mut unknown: Vec<_> = arguments
        .keys()
        .filter(|name| is_closed && is_unknown(name))
        .map(String::as_str)
        .collect();
    unknown.sort_unstable();
    if !unknown.is_empty() {
        let detail = format!(
            "Unexpected argument(s) for '{}': {}",
            spec.name,
            unknown.join(", ")
        );
        return Err(ArgumentError::new("*", "is not a known name", detail).into());
    }
    Ok(arguments)
}
