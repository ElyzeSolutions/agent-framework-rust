//! Metadata of the protocol in the open properties of the framework.

use std::collections::HashMap;

use agent_framework_core::types::JsonMap;
use serde_json::Value;

/// The key of the metadata of the protocol in `additional_properties`.
pub const A2A_METADATA: &str = "a2a";
/// The old key. Answers still have it too, for programs that read it.
const LEGACY_METADATA: &str = "a2a_metadata";

/// Metadata as it is in the types of the protocol.
type Wire = Option<HashMap<String, Value>>;

/// Joins metadata. The later value wins.
pub(crate) fn joined<const N: usize>(metadata: [&Wire; N]) -> JsonMap {
    let all = metadata.into_iter().flatten().flatten();
    all.map(|(key, value)| (key.clone(), value.clone()))
        .collect()
}

/// The open properties of an answer. There are none without metadata.
#[cfg(any(feature = "client", feature = "hosting", feature = "server"))]
pub(crate) fn properties(metadata: JsonMap) -> Option<JsonMap> {
    if metadata.is_empty() {
        return None;
    }
    let mut properties = JsonMap::new();
    properties.insert(LEGACY_METADATA.to_owned(), metadata.clone().into());
    properties.insert(A2A_METADATA.to_owned(), metadata.into());
    Some(properties)
}

/// The open properties of a message of a caller.
#[cfg(any(feature = "hosting", feature = "server"))]
pub(crate) fn message_properties(metadata: &Wire) -> JsonMap {
    properties(joined([metadata])).unwrap_or_default()
}

/// Metadata for the protocol. An empty object is left out.
pub(crate) fn to_wire(metadata: &JsonMap) -> Wire {
    let all = metadata.iter();
    let all: HashMap<_, _> = all
        .map(|(key, value)| (key.clone(), value.clone()))
        .collect();
    (!all.is_empty()).then_some(all)
}

/// The metadata that a program put on a message.
pub(super) fn of_message(properties: &JsonMap) -> Wire {
    let found = properties.get(A2A_METADATA).or_else(|| {
        let old = properties.get(LEGACY_METADATA)?;
        tracing::warn!("the property `a2a_metadata` is deprecated; use `a2a`");
        Some(old)
    });
    to_wire(found?.as_object()?)
}
