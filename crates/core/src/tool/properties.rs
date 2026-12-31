//! JSON of the program on the result of a tool.

use std::sync::{Arc, Mutex, PoisonError};

use agent_framework_types::JsonMap;
use serde_json::Value;

/// JSON that a tool puts on the result of its call, beside the contents. The model never sees it, and a store keeps it.
///
/// All copies belong to the same call. The loop gives each call a new one, and it writes the values into the `additional_properties`
/// of the function result when the tool ends well.
#[derive(Debug, Clone, Default)]
pub struct ResultProperties(Arc<Mutex<JsonMap>>);

impl ResultProperties {
    /// Sets a value. It takes the place of a value with the same key.
    pub fn set(&self, key: impl Into<String>, value: impl Into<Value>) {
        let mut properties = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        properties.insert(key.into(), value.into());
    }

    /// Takes all values. The loop does it after the call.
    #[must_use]
    pub fn take(&self) -> JsonMap {
        std::mem::take(&mut self.0.lock().unwrap_or_else(PoisonError::into_inner))
    }
}
