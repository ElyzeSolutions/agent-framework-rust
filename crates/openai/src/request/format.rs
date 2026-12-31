//! The form of the answer: the field `text`.

use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{JsonSchemaFormat, ResponseFormat};
use serde_json::Value;

use super::item::{Item, is_set};
use super::search::wrong;
use super::strict;

/// Puts the form of the answer into `text`.
pub(super) fn write(text: Option<Value>, format: Option<Value>) -> Result<Option<JsonMap>> {
    let mut text = match text {
        None | Some(Value::Null) => None,
        Some(Value::Object(text)) => Some(text),
        Some(_) => return Err(wrong("text must be a mapping when provided.")),
    };
    if let Some(format) = format {
        let text = text.get_or_insert_default();
        if text.get("format").is_some_and(|known| *known != format) {
            return Err(wrong("Conflicting response_format definitions detected."));
        }
        text.insert("format".to_owned(), format);
    }
    Ok(text)
}

/// A typed format as the service wants it.
pub(crate) fn typed(format: &ResponseFormat) -> Result<Value> {
    Ok(match format {
        ResponseFormat::Text => Item::new("text").into(),
        ResponseFormat::JsonObject => Item::new("json_object").into(),
        ResponseFormat::JsonSchema(format) => schema(format)?,
        ResponseFormat::Other(map) => open(map)?,
        _ => return Err(wrong("The client does not know this response format.")),
    })
}

fn schema(format: &JsonSchemaFormat) -> Result<Value> {
    let schema = if format.strict {
        strict::schema(&format.schema)?
    } else {
        Value::clone(&format.schema)
    };
    let name = if format.name.is_empty() {
        "response"
    } else {
        &format.name
    };
    let item = Item::new("json_schema")
        .with("name", strict::name(name))
        .with("schema", schema)
        .with("strict", format.strict)
        .maybe("description", format.description.as_deref());
    Ok(item.into())
}

/// An open form: the one of the Responses API, the one of Chat Completions, or only a JSON schema.
pub(super) fn open(format: &JsonMap) -> Result<Value> {
    const SCHEMA_KEYS: [&str; 6] = ["properties", "anyOf", "oneOf", "allOf", "$ref", "$defs"];
    if let Some(inner @ Value::Object(_)) = format.get("format") {
        return Ok(inner.clone());
    }
    let kind = format.get("type").filter(|kind| !kind.is_null());
    match kind.map(Value::as_str) {
        Some(Some("json_schema")) => named_schema(format),
        Some(Some(kind @ ("json_object" | "text"))) => Ok(Item::new(kind).into()),
        Some(Some("object" | "array" | "string" | "number" | "integer" | "boolean" | "null")) => {
            Ok(only_schema(format))
        }
        None if SCHEMA_KEYS.iter().any(|key| format.contains_key(*key)) => Ok(only_schema(format)),
        _ => Err(wrong(
            "Unsupported response_format provided for Responses client.",
        )),
    }
}

fn named_schema(format: &JsonMap) -> Result<Value> {
    let section = match format.get("json_schema") {
        None => format,
        Some(Value::Object(section)) => section,
        Some(_) => {
            return Err(wrong("json_schema response_format must be a mapping."));
        }
    };
    let schema = section.get("schema").filter(|schema| !schema.is_null());
    let schema = schema.ok_or_else(|| wrong("json_schema response_format requires a schema."))?;
    let name = section
        .get("name")
        .filter(|name| is_set(name))
        .or_else(|| section.get("title").filter(|title| is_set(title)))
        .or_else(|| schema.get("title").filter(|title| is_set(title)));
    let description = section.get("description").filter(|text| !text.is_null());
    let item = Item::new("json_schema")
        .with("name", name_text(name))
        .with("schema", schema.clone())
        .maybe("strict", section.get("strict").cloned())
        .maybe("description", description.cloned());
    Ok(item.into())
}

pub(crate) fn only_schema(format: &JsonMap) -> Value {
    let mut schema = format.clone();
    // The service refuses the title in this mode, so it is only the name.
    let name = schema.get("title").filter(|name| is_set(name)).cloned();
    // `remove` would change the order of the other keys when an application keeps the order.
    schema.retain(|key, _| key != "title");
    let mut schema = Value::Object(schema);
    // Nobody asked for the strict mode here. The service refuses it for an object that is open on purpose.
    let strict = strict::close(&mut schema);
    Item::new("json_schema")
        .with("name", name_text(name.as_ref()))
        .with("schema", schema)
        .with("strict", strict)
        .into()
}

fn name_text(name: Option<&Value>) -> String {
    match name {
        None => "response".to_owned(),
        Some(Value::String(name)) => name.clone(),
        Some(other) => other.to_string(),
    }
}
