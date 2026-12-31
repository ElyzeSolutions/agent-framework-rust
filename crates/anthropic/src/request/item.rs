//! Small helpers to write JSON objects.

use agent_framework_core::types::{Error, ErrorKind, JsonMap};
use serde_json::Value;

/// A JSON object with a type.
pub(super) struct Item(JsonMap);

impl Item {
    /// Starts an object with `type`.
    pub(super) fn new(kind: &str) -> Self {
        Self(JsonMap::new()).with("type", kind)
    }

    /// Adds a field.
    pub(super) fn with(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.0.insert(key.to_owned(), value.into());
        self
    }

    /// Adds a field when there is a value.
    pub(super) fn maybe(self, key: &str, value: Option<impl Into<Value>>) -> Self {
        match value {
            Some(value) => self.with(key, value),
            None => self,
        }
    }

    /// The object.
    pub(super) fn into_map(self) -> JsonMap {
        self.0
    }
}

impl From<Item> for Value {
    fn from(item: Item) -> Self {
        Self::Object(item.0)
    }
}

/// The type of a block.
pub(super) fn kind(block: &Value) -> &str {
    block
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or_default()
}

pub(super) fn not_empty(text: Option<&str>) -> Option<&str> {
    text.filter(|text| !text.is_empty())
}

/// The error for a request that the service would refuse.
pub(crate) fn wrong(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::ChatClientInvalidRequest, text)
}
