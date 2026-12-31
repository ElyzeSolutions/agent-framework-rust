//! Small helpers for JSON.

use agent_framework_types::{Error, ErrorKind, JsonMap, Result};
use serde::de::DeserializeOwned;
use serde_json::Value;

/// The text of a value with sorted keys, so that equal values have equal texts.
pub(crate) fn canonical(value: &Value) -> String {
    fn sorted(value: &Value) -> Value {
        match value {
            Value::Array(items) => items.iter().map(sorted).collect(),
            Value::Object(map) => {
                let mut entries: Vec<_> = map.iter().collect();
                entries.sort_by_key(|(key, _)| *key);
                let entries = entries.into_iter();
                Value::Object(
                    entries
                        .map(|(key, value)| (key.clone(), sorted(value)))
                        .collect(),
                )
            }
            _ => value.clone(),
        }
    }
    sorted(value).to_string()
}

/// Reads the options for one store into the type of the store. Give the type `#[serde(deny_unknown_fields)]`: so an option that the
/// store does not know is an error and not lost.
///
/// # Errors
///
/// An option has a wrong name or a wrong value.
pub fn read_options<T: DeserializeOwned>(options: &JsonMap) -> Result<T> {
    serde_json::from_value(Value::Object(options.clone())).map_err(|error| {
        Error::new(
            ErrorKind::InvalidValue,
            format!("The store cannot use these options: {error}"),
        )
        .with_source(error)
    })
}
