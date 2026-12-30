//! Open properties: JSON values that the framework carries and does not read.
//!
//! A provider keeps its keys in a namespace: `{"openai": {"item_id": "fc_1"}}`.

use serde_json::Value;

/// A JSON object.
pub type JsonMap = serde_json::Map<String, Value>;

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
pub fn merge_properties(existing: &mut JsonMap, incoming: JsonMap, incoming_wins: bool) {
    for (key, new) in incoming {
        match (existing.get_mut(&key), new) {
            (Some(Value::Object(old)), Value::Object(new)) => {
                for (key, value) in new {
                    if incoming_wins || !old.contains_key(&key) {
                        old.insert(key, value);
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
