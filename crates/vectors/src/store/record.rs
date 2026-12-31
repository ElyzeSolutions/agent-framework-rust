//! A record in the form for a store.

use std::collections::BTreeMap;

use agent_framework_types::{JsonMap, Result};
use serde_json::Value;

use crate::definition::Definition;
use crate::key::Key;
use crate::vector::Vector;

/// A record in the form for a store. All names are the names in the store.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct StoredRecord {
    /// The key and the data fields.
    pub values: JsonMap,
    /// The vectors. A field without a vector is not in the map.
    pub vectors: BTreeMap<String, Vector>,
}

impl StoredRecord {
    /// The key. `None`: the store must make one.
    ///
    /// # Errors
    ///
    /// The value is not a key of the type of the definition.
    pub fn key(&self, definition: &Definition) -> Result<Option<Key>> {
        match self.values.get(definition.key().storage_name()) {
            None | Some(Value::Null) => Ok(None),
            Some(value) => Key::from_json(value, definition.key_type()).map(Some),
        }
    }

    /// Sets the key.
    pub fn set_key(&mut self, key: &Key, definition: &Definition) {
        let name = definition.key().storage_name().to_owned();
        self.values.insert(name, key.to_json());
    }
}
