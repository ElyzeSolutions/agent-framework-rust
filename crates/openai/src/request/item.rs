//! Small helpers to write JSON objects and to read the properties of a content.

use agent_framework_core::types::{Content, JsonMap, get_property};
use serde_json::Value;

/// A JSON object with a type.
pub(crate) struct Item(JsonMap);

impl Item {
    /// Starts an object with `type`.
    pub(crate) fn new(kind: &str) -> Self {
        Self(JsonMap::new()).with("type", kind)
    }

    /// Adds a field.
    pub(crate) fn with(mut self, key: &str, value: impl Into<Value>) -> Self {
        self.0.insert(key.to_owned(), value.into());
        self
    }

    /// Adds a field when there is a value.
    pub(crate) fn maybe(self, key: &str, value: Option<impl Into<Value>>) -> Self {
        match value {
            Some(value) => self.with(key, value),
            None => self,
        }
    }

    /// The object.
    pub(crate) fn into_map(self) -> JsonMap {
        self.0
    }
}

impl From<Item> for Value {
    fn from(item: Item) -> Self {
        Self::Object(item.0)
    }
}

/// Reads a fact of the provider: first in the object `openai`, then the old keys. A `null` in the object counts as an answer.
pub(crate) fn fact<'a>(properties: &'a JsonMap, key: &str, old: &str) -> Option<&'a Value> {
    get_property(properties, "openai", key).or_else(|| properties.get(old))
}

/// A property with a text that is not empty.
pub(crate) fn text<'a>(properties: &'a JsonMap, key: &str) -> Option<&'a str> {
    not_empty(properties.get(key).and_then(Value::as_str))
}

pub(crate) fn not_empty(text: Option<&str>) -> Option<&str> {
    text.filter(|text| !text.is_empty())
}

/// The item of the service behind a content, when this process still has it.
pub(crate) fn raw_item(content: &Content) -> Option<&JsonMap> {
    content.raw.get::<Value>().and_then(Value::as_object)
}

/// True for a value that Python counts as true.
pub(crate) fn is_set(value: &Value) -> bool {
    match value {
        Value::Null => false,
        Value::Bool(is_true) => *is_true,
        Value::Number(number) => number.as_f64() != Some(0.0),
        Value::String(text) => !text.is_empty(),
        Value::Array(items) => !items.is_empty(),
        Value::Object(fields) => !fields.is_empty(),
    }
}
