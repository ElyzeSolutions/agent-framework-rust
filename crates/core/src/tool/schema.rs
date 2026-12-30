//! JSON schemas of arguments.

use agent_framework_types::JsonMap;
use serde_json::Value;

/// Sorts the keys of a schema at each depth. The order of lists stays. So each process sends the same bytes, and the prompt cache of
/// the service works.
#[must_use]
pub fn canonical_schema(schema: Value) -> Value {
    match schema {
        Value::Object(map) => {
            let mut entries: Vec<(String, Value)> = map.into_iter().collect();
            entries.sort_by(|a, b| a.0.cmp(&b.0));
            let sorted = entries
                .into_iter()
                .map(|(key, value)| (key, canonical_schema(value)));
            Value::Object(sorted.collect::<JsonMap>())
        }
        Value::Array(items) => Value::Array(items.into_iter().map(canonical_schema).collect()),
        other => other,
    }
}

/// The schema of a Rust type.
#[cfg(feature = "schema")]
#[must_use]
pub fn schema_of<T: schemars::JsonSchema>() -> Value {
    let settings = schemars::generate::SchemaSettings::draft2020_12();
    let mut schema = settings.into_generator().into_root_schema_for::<T>();
    schema.remove("$schema");
    canonical_schema(schema.into())
}
