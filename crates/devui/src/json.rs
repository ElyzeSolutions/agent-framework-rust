//! Reads and changes JSON whose form nobody checked.

use serde_json::Value;

pub(crate) trait Json {
    /// The field with this name. A missing field is `null`, and so is each field of a value that is no object.
    fn at(&self, name: &str) -> &Value;

    /// Writes a field of an object.
    fn set(&mut self, name: &str, value: Value);
}

impl Json for Value {
    fn at(&self, name: &str) -> &Value {
        self.get(name).unwrap_or(&Value::Null)
    }

    fn set(&mut self, name: &str, value: Value) {
        if let Some(fields) = self.as_object_mut() {
            fields.insert(name.to_owned(), value);
        }
    }
}
