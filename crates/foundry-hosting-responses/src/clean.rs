//! Keeps the notes of the host away from the caller, and the ones of a caller away from the host.

use agent_framework_core::types::JsonMap;
use serde_json::Value;

/// The private notes of the host on an item or an answer.
pub(crate) const PRIVATE: &str = "internal_metadata";
/// The server packages of Microsoft keep such notes also here, inside of the public metadata.
const RESERVED: &str = "_internal_metadata";

/// Removes all private notes. A request goes through here before anybody reads it, and each JSON before it goes to a caller.
pub(crate) fn clean(value: &mut Value) {
    match value {
        Value::Object(map) => clean_map(map),
        Value::Array(items) => items.iter_mut().for_each(clean),
        _ => {}
    }
}

/// The same for the fields of an object.
pub(crate) fn clean_map(map: &mut JsonMap) {
    map.remove(PRIVATE);
    let metadata = map.get_mut("metadata").and_then(Value::as_object_mut);
    if metadata.is_some_and(|metadata| metadata.remove(RESERVED).is_some() && metadata.is_empty()) {
        map.remove("metadata");
    }
    map.values_mut().for_each(clean);
}

/// A copy without private notes.
pub(crate) fn cleaned(value: &Value) -> Value {
    let mut value = value.clone();
    clean(&mut value);
    value
}
