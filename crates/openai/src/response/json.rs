//! Reads fields of provider JSON, and builds the properties of a content.
//!
//! The service adds fields and item types without notice. So a field of an odd type counts as absent and never fails an answer.

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{
    Arguments, ErrorKind, JsonMap, Letters, Raw, Result, spaced_json,
};
use bytes::Bytes;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::errors::unreadable;
use super::repair::repaired;

/// The JSON text that the service sent: one event, or a whole body.
///
/// It is the text as it came. Only a text that a strict reader refuses, for example with half of an emoji, is written again.
///
/// It is in [`Raw`] of each update and each answer: `update.raw.get::<RawJson>()`. A content that comes from an output item has the
/// item there as a [`Value`].
#[derive(Clone, PartialEq, Eq)]
pub struct RawJson(pub(crate) Bytes);

impl RawJson {
    /// The bytes of the text.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// Reads the text into a type of yours, for example a [`Value`]. A type that leaves out large fields is faster.
    ///
    /// # Errors
    ///
    /// The JSON does not have the form of the type.
    pub fn read<T: DeserializeOwned>(&self) -> Result<T> {
        Ok(serde_json::from_slice(&self.0)?)
    }

    /// Reads the text for the parser. An error says that the service sent something that is not an answer.
    pub(crate) fn parse<'a, T: serde::Deserialize<'a>>(&'a self) -> Result<T> {
        serde_json::from_slice(&self.0).map_err(unreadable)
    }

    /// Reads the text with `read`. When it is not readable, reads it one more time without its odd values.
    ///
    /// `read` must change nothing before it knows the text.
    pub(crate) fn tolerant<T>(&self, mut read: impl FnMut(&Self) -> Result<T>) -> Result<T> {
        let result = read(self);
        match &result {
            Err(error) if error.kind() == ErrorKind::ChatClientInvalidResponse => {
                repaired(&self.0).map_or(result, |text| read(&Self(text)))
            }
            _ => result,
        }
    }
}

impl fmt::Debug for RawJson {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The text can hold private data of a conversation.
        write!(f, "RawJson({} bytes)", self.0.len())
    }
}

/// Reads fields of a JSON object. A value that is not an object has no fields.
pub(crate) trait Fields {
    /// A field that is there and is not `null`.
    fn field(&self, key: &str) -> Option<&Value>;

    /// A text, also an empty one.
    fn text(&self, key: &str) -> Option<&str> {
        self.field(key)?.as_str()
    }

    /// A text that is not empty.
    fn filled(&self, key: &str) -> Option<&str> {
        self.text(key).filter(|text| !text.is_empty())
    }

    /// A text of its own that is not empty.
    fn name(&self, key: &str) -> Option<String> {
        self.filled(key).map(str::to_owned)
    }

    /// A whole number, also in the form `12.0`.
    fn number(&self, key: &str) -> Option<i64> {
        let value = self.field(key)?;
        value.as_i64().or_else(|| whole(value.as_f64()?))
    }

    /// A list, or an empty one.
    fn list(&self, key: &str) -> &[Value] {
        self.field(key)
            .and_then(Value::as_array)
            .map_or(&[], Vec::as_slice)
    }

    /// The type of an item, a part or an annotation.
    fn kind(&self) -> &str {
        self.text("type").unwrap_or_default()
    }

    /// `id`, else `call_id`, else an empty text.
    fn item_or_call_id(&self) -> String {
        let id = self.filled("id").or_else(|| self.filled("call_id"));
        id.unwrap_or_default().to_owned()
    }

    /// The state of the item, as the provider names it.
    fn status(&self) -> Option<String> {
        self.text("status").map(str::to_owned)
    }
}

impl Fields for Value {
    fn field(&self, key: &str) -> Option<&Value> {
        self.get(key).filter(|value| !value.is_null())
    }
}

fn whole(number: f64) -> Option<i64> {
    // Each whole number below this one has an exact form.
    const LIMIT: f64 = 9_007_199_254_740_992.0;
    #[expect(
        clippy::cast_possible_truncation,
        reason = "the number is whole and in the range"
    )]
    (number.fract() == 0.0 && number.abs() < LIMIT).then_some(number as i64)
}

/// A value with something in it.
pub(crate) fn is_said(value: &Value) -> bool {
    match value {
        Value::Null | Value::Bool(false) => false,
        Value::String(text) => !text.is_empty(),
        Value::Array(list) => !list.is_empty(),
        Value::Object(map) => !map.is_empty(),
        _ => true,
    }
}

/// Takes a text out of an event without a copy.
pub(crate) fn take_text(event: &mut Value, key: &str) -> String {
    match event.get_mut(key).map(Value::take) {
        Some(Value::String(text)) => text,
        _ => String::new(),
    }
}

/// The arguments of a call. The provider sends them as a text or as an object.
pub(crate) fn arguments(value: Option<&Value>) -> Option<Arguments> {
    match value? {
        Value::Null => None,
        Value::String(text) => Some(Arguments::Text(text.clone())),
        Value::Object(map) => Some(Arguments::Map(map.clone())),
        other => Some(Arguments::Text(spaced_json(other, Letters::Ascii, false))),
    }
}

/// The output item behind a content.
pub(super) fn raw(item: &Arc<Value>) -> Raw {
    Raw::shared(Arc::clone(item) as _)
}

/// Properties of a content. The namespace `openai` is the main form. Older versions of the Python package wrote some keys flat, and
/// saved conversations and other readers still use them.
#[derive(Default)]
pub(crate) struct Props {
    ours: JsonMap,
    flat: JsonMap,
}

impl Props {
    /// A key in the namespace. An absent value sets nothing.
    pub(crate) fn ours(mut self, key: &str, value: impl Into<Value>) -> Self {
        put(&mut self.ours, key, value.into());
        self
    }

    /// An old flat key.
    pub(crate) fn flat(mut self, key: &str, value: impl Into<Value>) -> Self {
        put(&mut self.flat, key, value.into());
        self
    }

    /// The same key in both forms.
    pub(crate) fn both(self, key: &str, value: impl Into<Value>) -> Self {
        let value = value.into();
        self.ours(key, value.clone()).flat(key, value)
    }

    pub(crate) fn build(self) -> JsonMap {
        let mut all = self.flat;
        if !self.ours.is_empty() {
            all.insert("openai".to_owned(), Value::Object(self.ours));
        }
        all
    }
}

fn put(map: &mut JsonMap, key: &str, value: Value) {
    if !value.is_null() {
        map.insert(key.to_owned(), value);
    }
}

/// The identity of one part of one item. Parts with the same identity become one content.
pub(super) fn part_id(item_id: &str, index_name: &str, index: i64) -> String {
    let item_id = spaced_json(&Value::from(item_id), Letters::Ascii, false);
    format!(r#"["openai",{item_id},"{index_name}",{index}]"#)
}
