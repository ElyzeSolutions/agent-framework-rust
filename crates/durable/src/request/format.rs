//! The form of the answer, as it travels through the scheduler.

use std::sync::Arc;

use agent_framework_core::types::Result;
use agent_framework_core::{JsonSchemaFormat, ResponseFormat};
use serde_json::{Value, json};

use crate::invalid;

/// Python writes the kind under this key, too.
const KIND: &str = "__response_schema_type__";

pub(crate) fn write(format: &ResponseFormat) -> Value {
    match format {
        ResponseFormat::Text => json!({KIND: "text"}),
        ResponseFormat::JsonObject => json!({KIND: "json_object"}),
        ResponseFormat::JsonSchema(schema) => json!({
            KIND: "json_schema",
            "name": schema.name,
            "schema": *schema.schema,
            "strict": schema.strict,
            "description": schema.description,
        }),
        ResponseFormat::Other(format) => json!({KIND: "other", "format": format}),
        // The reader refuses it.
        _ => json!({KIND: "unknown"}),
    }
}

/// Reads a form that can also be the one of a service.
pub(super) fn read_any(value: Value) -> Result<ResponseFormat> {
    match value {
        Value::Object(map) if !map.contains_key(KIND) => Ok(ResponseFormat::Other(map)),
        other => read(other),
    }
}

/// An answer in another form than the caller wants is a wrong answer, so an unknown form is an error.
pub(super) fn read(value: Value) -> Result<ResponseFormat> {
    let Value::Object(mut map) = value else {
        return Err(invalid("response_format must be a JSON object."));
    };
    let kind = map.remove(KIND);
    match kind.as_ref().and_then(Value::as_str) {
        Some("text") => Ok(ResponseFormat::Text),
        Some("json_object") => Ok(ResponseFormat::JsonObject),
        Some("json_schema") => {
            let (Some(Value::String(name)), Some(schema)) =
                (map.remove("name"), map.remove("schema"))
            else {
                return Err(invalid("response_format needs a name and a schema."));
            };
            Ok(ResponseFormat::JsonSchema(JsonSchemaFormat {
                name,
                schema: Arc::new(schema),
                strict: map.get("strict").and_then(Value::as_bool).unwrap_or(true),
                description: match map.remove("description") {
                    Some(Value::String(text)) => Some(text),
                    _ => None,
                },
            }))
        }
        Some("other") => match map.remove("format") {
            Some(Value::Object(format)) => Ok(ResponseFormat::Other(format)),
            _ => Err(invalid("response_format needs a format.")),
        },
        Some("pydantic_model") => Err(invalid(
            "response_format names a Python class, and this program cannot load it. Send a JSON schema.",
        )),
        _ => Err(invalid("response_format has an unknown kind.")),
    }
}
