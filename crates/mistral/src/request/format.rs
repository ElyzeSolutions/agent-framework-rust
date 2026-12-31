//! The form of the answer.

use agent_framework_core::ResponseFormat;
use agent_framework_core::types::JsonMap;
use serde_json::{Value, json};

/// The name of a schema that has none.
const USUAL_NAME: &str = "response";

/// The field `response_format`. An answer as text needs none.
pub(super) fn write(format: &ResponseFormat) -> Option<Value> {
    match format {
        ResponseFormat::Text => None,
        ResponseFormat::JsonObject => Some(json!({"type": "json_object"})),
        ResponseFormat::JsonSchema(format) => {
            let mut section = json!({
                "name": format.name,
                "schema": *format.schema,
                "strict": format.strict,
            });
            if let (Some(section), Some(text)) = (section.as_object_mut(), &format.description) {
                section.insert("description".to_owned(), text.as_str().into());
            }
            Some(json!({"type": "json_schema", "json_schema": section}))
        }
        ResponseFormat::Other(map) => match map.get("type").and_then(Value::as_str) {
            Some("text") => None,
            Some("json_object") => Some(json!({"type": "json_object"})),
            Some("json_schema") => Some(envelope(map)),
            _ => Some(schema_alone(map)),
        },
    }
}

/// A map in the form of the API. The fields of the schema can stand in `json_schema`, or beside the type.
fn envelope(map: &JsonMap) -> Value {
    let section = map.get("json_schema").and_then(Value::as_object);
    let section = section.unwrap_or(map);
    let field = |name: &str| section.get(name).filter(|value| !value.is_null());
    let schema = field("schema").or_else(|| field("schema_definition"));
    let mut out = JsonMap::new();
    let name = field("name").cloned();
    out.insert("name".to_owned(), name.unwrap_or(USUAL_NAME.into()));
    out.insert(
        "schema".to_owned(),
        schema.cloned().unwrap_or_else(|| json!({})),
    );
    for name in ["description", "strict"] {
        if let Some(value) = field(name) {
            out.insert(name.to_owned(), value.clone());
        }
    }
    json!({"type": "json_schema", "json_schema": out})
}

/// A JSON schema without anything around it.
fn schema_alone(schema: &JsonMap) -> Value {
    let title = schema.get("title").and_then(Value::as_str);
    let name = title.unwrap_or(USUAL_NAME);
    json!({"type": "json_schema", "json_schema": {"name": name, "schema": schema, "strict": true}})
}
