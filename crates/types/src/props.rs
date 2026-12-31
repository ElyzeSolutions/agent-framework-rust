//! Open properties: JSON values that the framework carries and does not read.
//!
//! A provider keeps its keys in a namespace: `{"openai": {"item_id": "fc_1"}}`.

use serde_json::Value;

/// A JSON object.
pub type JsonMap = serde_json::Map<String, Value>;

/// The key in the properties of an answer for the tools that the model saw: `{name: {"description", "input_schema"}}`.
///
/// `"schema_changed": true` marks a name that had more than one schema. An evaluation reads this key.
pub const TOOL_DEFINITIONS: &str = "agent_framework.evaluation";

/// The mark in one definition of [`TOOL_DEFINITIONS`].
const SCHEMA_CHANGED: &str = "schema_changed";

/// Reads `properties[namespace][key]`.
#[must_use]
pub fn get_property<'a>(properties: &'a JsonMap, namespace: &str, key: &str) -> Option<&'a Value> {
    properties.get(namespace)?.as_object()?.get(key)
}

/// Returns a copy with `properties[namespace][key] = value`. A namespace that is not an object is replaced.
#[must_use]
pub fn with_property(
    properties: &JsonMap,
    namespace: &str,
    key: &str,
    value: impl Into<Value>,
) -> JsonMap {
    let mut changed = properties.clone();
    if let Some(Value::Object(inner)) = changed.get_mut(namespace) {
        inner.insert(key.to_owned(), value.into());
    } else {
        let inner = JsonMap::from_iter([(key.to_owned(), value.into())]);
        changed.insert(namespace.to_owned(), Value::Object(inner));
    }
    changed
}

/// Adds `incoming` to `existing`, one level deep: when both have an object under the same key, the two objects are joined.
/// For a value that both have, `incoming_wins` decides.
///
/// Under [`TOOL_DEFINITIONS`] a definition also keeps the fact that its schema changed.
pub fn merge_properties(existing: &mut JsonMap, incoming: JsonMap, incoming_wins: bool) {
    for (key, new) in incoming {
        match (existing.get_mut(&key), new) {
            (Some(Value::Object(old)), Value::Object(new)) => {
                let is_definitions = key == TOOL_DEFINITIONS;
                for (key, mut value) in new {
                    match old.get_mut(&key) {
                        Some(current) => {
                            if is_definitions {
                                mark_change(current, &mut value);
                            }
                            if incoming_wins {
                                *current = value;
                            }
                        }
                        None => {
                            old.insert(key, value);
                        }
                    }
                }
            }
            (Some(old), new) => {
                if incoming_wins {
                    *old = new;
                }
            }
            (None, new) => {
                existing.insert(key, new);
            }
        }
    }
}

/// Marks both definitions when their schemas differ, or when one of them has the mark. So the mark stays, whichever wins.
fn mark_change(one: &mut Value, other: &mut Value) {
    let (Value::Object(one), Value::Object(other)) = (one, other) else {
        return;
    };
    let has_mark =
        |definition: &JsonMap| definition.get(SCHEMA_CHANGED) == Some(&Value::Bool(true));
    if has_mark(one) || has_mark(other) || one.get("input_schema") != other.get("input_schema") {
        for definition in [one, other] {
            definition.insert(SCHEMA_CHANGED.to_owned(), Value::Bool(true));
        }
    }
}
