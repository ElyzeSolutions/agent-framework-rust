//! Reads fields of the JSON of the service.
//!
//! The service adds fields and types without notice. So a field of an odd type counts as absent and never fails an answer.

use std::fmt;

use agent_framework_core::types::{JsonMap, Result};
use bytes::Bytes;
use serde::de::DeserializeOwned;
use serde_json::Value;

use super::errors::unreadable;
use crate::NAMESPACE;

/// The JSON text that the service sent: one event, or a whole body.
///
/// It is in [`Raw`](agent_framework_core::types::Raw) of each update and each answer: `update.raw.get::<RawJson>()`. A content has
/// its block there as a [`Value`].
#[derive(Clone, PartialEq, Eq)]
pub struct RawJson(pub(super) Bytes);

impl RawJson {
    /// The bytes of the text.
    #[must_use]
    pub fn as_bytes(&self) -> &[u8] {
        &self.0
    }

    /// Reads the text into a type of yours, for example a [`Value`].
    ///
    /// # Errors
    ///
    /// The JSON does not have the form of the type.
    pub fn read<T: DeserializeOwned>(&self) -> Result<T> {
        Ok(serde_json::from_slice(&self.0)?)
    }

    /// Reads the text for the parser. An error says that the service sent something that is not an answer.
    pub(super) fn parse(&self) -> Result<Value> {
        serde_json::from_slice(&self.0).map_err(unreadable)
    }
}

impl fmt::Debug for RawJson {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        // The text can hold private data of a conversation.
        write!(f, "RawJson({} bytes)", self.0.len())
    }
}

/// Reads fields of a JSON object. A value that is not an object has no fields.
pub(super) trait Fields {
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

    fn number(&self, key: &str) -> Option<i64> {
        self.field(key)?.as_i64()
    }

    /// A list, or an empty one.
    fn list(&self, key: &str) -> &[Value] {
        let list = self.field(key).and_then(Value::as_array);
        list.map_or(&[], Vec::as_slice)
    }

    /// The type of an event, a block or a citation.
    fn kind(&self) -> &str {
        self.text("type").unwrap_or_default()
    }
}

impl Fields for Value {
    fn field(&self, key: &str) -> Option<&Value> {
        self.get(key).filter(|value| !value.is_null())
    }
}

/// One property in the namespace of this provider.
pub(super) fn own_property(key: &str, value: impl Into<Value>) -> JsonMap {
    let own = JsonMap::from_iter([(key.to_owned(), value.into())]);
    JsonMap::from_iter([(NAMESPACE.to_owned(), own.into())])
}
