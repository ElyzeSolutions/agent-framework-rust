//! The form of the answer.

use std::sync::Arc;

use agent_framework_types::JsonMap;
use serde_json::{Value, json};

/// The field that holds a value that is not an object.
pub(crate) const DATA: &str = "data";
/// Where a schema keeps the parts that it uses more than once.
const DEFINITIONS: [&str; 2] = ["$defs", "definitions"];

/// The form of the answer.
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum ResponseFormat {
    /// Normal text.
    Text,
    /// Any JSON object.
    JsonObject,
    /// JSON that follows a schema.
    JsonSchema(JsonSchemaFormat),
    /// The form that one service knows. It goes into the request as it is.
    Other(JsonMap),
}

/// A schema for the answer.
#[derive(Debug, Clone, PartialEq)]
pub struct JsonSchemaFormat {
    /// The name for the service.
    pub name: String,
    /// The JSON schema.
    pub schema: Arc<Value>,
    /// The service follows the schema exactly.
    pub strict: bool,
    /// What the answer is for.
    pub description: Option<String>,
}

impl ResponseFormat {
    /// The schema of a Rust type. Read the answer with [`AgentResponse::parse`](crate::types::AgentResponse::parse).
    #[cfg(feature = "schema")]
    #[must_use]
    pub fn of<T: schemars::JsonSchema>() -> Self {
        Self::JsonSchema(JsonSchemaFormat::of::<T>())
    }

    /// A schema with a name. The service follows it exactly.
    pub fn schema(name: impl Into<String>, schema: Value) -> Self {
        Self::JsonSchema(JsonSchemaFormat::new(name, schema))
    }
}

impl JsonSchemaFormat {
    /// The schema of a Rust type, with the name of the type.
    #[cfg(feature = "schema")]
    #[must_use]
    pub fn of<T: schemars::JsonSchema>() -> Self {
        Self::new(T::schema_name(), crate::schema_of::<T>())
    }

    /// A schema with a name. The service follows it exactly.
    pub fn new(name: impl Into<String>, schema: Value) -> Self {
        Self {
            name: name.into(),
            schema: Arc::new(crate::canonical_schema(schema)),
            strict: true,
            description: None,
        }
    }

    /// Puts a schema that is not an object into the field `data` of one, because services want an object. The answer then has the
    /// value in this field. Says if it did it.
    #[must_use]
    pub fn in_object(self) -> (Self, bool) {
        if self.schema.get("type").and_then(Value::as_str) == Some("object") {
            return (self, false);
        }
        let mut data = Value::clone(&self.schema);
        let mut schema = JsonMap::new();
        for key in DEFINITIONS {
            // The references in the schema start at the root.
            let definitions = data.as_object_mut().and_then(|data| data.remove(key));
            schema.extend(definitions.map(|definitions| (key.to_owned(), definitions)));
        }
        point_to_data(&mut data);
        for definitions in schema.values_mut().filter_map(Value::as_object_mut) {
            definitions.values_mut().for_each(point_to_data);
        }
        schema.insert("type".to_owned(), "object".into());
        schema.insert("properties".to_owned(), json!({DATA: data}));
        schema.insert("required".to_owned(), json!([DATA]));
        schema.insert("additionalProperties".to_owned(), false.into());
        let schema = Arc::new(crate::canonical_schema(schema.into()));
        (Self { schema, ..self }, true)
    }
}

/// The schema is at another place now, so a reference to one of its parts goes there too. The definitions stay at the root.
fn point_to_data(schema: &mut Value) {
    let Some(fields) = schema.as_object_mut() else {
        return;
    };
    if let Some(Value::String(reference)) = fields.get_mut("$ref")
        && let Some(place) = reference.strip_prefix('#')
    {
        let is_definition = |key: &&str| {
            let rest = place.strip_prefix('/').and_then(|it| it.strip_prefix(*key));
            rest.is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
        };
        let is_place = place.is_empty() || place.starts_with('/');
        if is_place && !DEFINITIONS.iter().any(is_definition) {
            *reference = format!("#/properties/{DATA}{place}");
        }
    }
    for (key, value) in fields {
        // Only these keys have schemas. A constant or an example can look like one.
        match (key.as_str(), value) {
            (key, Value::Object(all)) if MAPS.contains(&key) => {
                all.values_mut().for_each(point_to_data);
            }
            (key, Value::Array(all)) if LISTS.contains(&key) => {
                all.iter_mut().for_each(point_to_data);
            }
            (key, value) if SCHEMAS.contains(&key) => point_to_data(value),
            _ => {}
        }
    }
}

/// The keys of a schema with schemas by name.
const MAPS: [&str; 6] = [
    "$defs",
    "definitions",
    "dependencies",
    "dependentSchemas",
    "patternProperties",
    "properties",
];

/// The keys with a list of schemas.
const LISTS: [&str; 5] = ["allOf", "anyOf", "items", "oneOf", "prefixItems"];

/// The keys with one schema.
const SCHEMAS: [&str; 12] = [
    "additionalItems",
    "additionalProperties",
    "contains",
    "contentSchema",
    "else",
    "if",
    "items",
    "not",
    "propertyNames",
    "then",
    "unevaluatedItems",
    "unevaluatedProperties",
];
