//! Keeps the definitions of tools and prompts as the server sent them.
//!
//! The types of the SDK have only the members that it knows, and lose all others, for example `execution` or a hint of the server. So the
//! HTTP transport puts the complete definition beside the one for the SDK, under a key of our own in `_meta`, and the link takes it from there.
//! It stays there also in the memory of the SDK. A child process speaks directly to the SDK, so there the unknown members are still lost.

use agent_framework_core::types::JsonMap;
use serde_json::Value;

/// The place of the complete definition. What a server writes there is replaced.
const KEY: &str = "agent-framework-rust/definition";

/// The members of a result that have definitions.
const LISTS: [&str; 2] = ["tools", "prompts"];

/// Puts the complete definitions into a message of the server, before the SDK reads it.
#[cfg(feature = "http")]
pub(super) fn keep(message: &mut Value) {
    let Some(result) = message.get_mut("result").and_then(Value::as_object_mut) else {
        return;
    };
    for item in items(result) {
        let Value::Object(definition) = item else {
            continue;
        };
        let complete = Value::Object(definition.clone());
        let meta = definition.entry("_meta").or_insert(Value::Null);
        if meta.is_null() {
            *meta = Value::Object(JsonMap::new());
        }
        // The SDK refuses any other value.
        if let Value::Object(meta) = meta {
            meta.insert(KEY.into(), complete);
        }
    }
}

/// The same for the text of a message. `None`: it has no definitions.
#[cfg(feature = "http")]
pub(super) fn keep_in_text(message: &str) -> Option<String> {
    let has_list = LISTS
        .iter()
        .any(|list| message.contains(&format!("\"{list}\"")));
    if !has_list {
        return None;
    }
    let mut message = serde_json::from_str(message).ok()?;
    keep(&mut message);
    Some(message.to_string())
}

/// Puts the complete definitions in the place of those of the SDK.
pub(super) fn restore(mut result: JsonMap) -> JsonMap {
    for item in items(&mut result) {
        let meta = item.get_mut("_meta").and_then(Value::as_object_mut);
        if let Some(complete) = meta.and_then(|meta| meta.remove(KEY)) {
            *item = complete;
        }
    }
    result
}

fn items(result: &mut JsonMap) -> impl Iterator<Item = &mut Value> {
    let lists = result
        .iter_mut()
        .filter(|(name, _)| LISTS.contains(&name.as_str()));
    lists.filter_map(|(_, list)| list.as_array_mut()).flatten()
}
