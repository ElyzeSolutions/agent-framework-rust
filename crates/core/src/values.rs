//! Values of the program that go with a run.

use std::fmt;

use agent_framework_types::JsonMap;
use serde_json::Value;

/// Values of the program for tools, middleware and the transport. The model never sees them, and no store keeps them.
///
/// A Rust value is found by its type, a JSON value by its name.
#[derive(Clone, Default)]
pub struct Values {
    typed: http::Extensions,
    json: JsonMap,
}

/// A value can be a secret, so only the names are shown.
impl fmt::Debug for Values {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Values")
            .field("typed", &self.typed.len())
            .field("json", &Names(&self.json))
            .finish()
    }
}

/// Shows the names of open JSON and not the values.
pub(crate) struct Names<'a>(pub(crate) &'a JsonMap);

impl fmt::Debug for Names<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.0.keys()).finish()
    }
}

impl Values {
    /// No values.
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// Adds a Rust value. It takes the place of a value of the same type.
    #[must_use]
    pub fn with<T: Clone + Send + Sync + 'static>(mut self, value: T) -> Self {
        self.typed.insert(value);
        self
    }

    /// Adds a JSON value.
    #[must_use]
    pub fn with_json(mut self, name: impl Into<String>, value: impl Into<Value>) -> Self {
        self.json.insert(name.into(), value.into());
        self
    }

    /// The Rust value of this type.
    #[must_use]
    pub fn get<T: Send + Sync + 'static>(&self) -> Option<&T> {
        self.typed.get()
    }

    /// The JSON value with this name.
    #[must_use]
    pub fn json(&self, name: &str) -> Option<&Value> {
        self.json.get(name)
    }

    /// All Rust values. A client gives them to the transport.
    #[must_use]
    pub fn typed(&self) -> &http::Extensions {
        &self.typed
    }

    /// All Rust values, to change them.
    pub fn typed_mut(&mut self) -> &mut http::Extensions {
        &mut self.typed
    }

    /// All JSON values.
    #[must_use]
    pub fn all_json(&self) -> &JsonMap {
        &self.json
    }

    /// All JSON values, to change them.
    pub fn all_json_mut(&mut self) -> &mut JsonMap {
        &mut self.json
    }

    /// Adds other values. They take the place of values with the same type or name.
    pub fn extend(&mut self, other: Self) {
        self.typed.extend(other.typed);
        self.json.extend(other.json);
    }
}
