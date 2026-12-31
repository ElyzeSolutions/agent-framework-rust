//! The form of the answer: the field `outputConfig`.

use agent_framework_core::ResponseFormat;
use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use serde_json::{Value, json};

const DEFAULT_NAME: &str = "output_schema";
const LONGEST_NAME: usize = 64;

/// Keys with one schema.
const ONE: [&str; 9] = [
    "items",
    "additionalProperties",
    "contains",
    "not",
    "if",
    "then",
    "else",
    "propertyNames",
    "additionalItems",
];
/// Keys with a list of schemas.
const LISTS: [&str; 5] = ["anyOf", "oneOf", "allOf", "prefixItems", "items"];
/// Keys with schemas by name.
const MAPS: [&str; 5] = [
    "properties",
    "$defs",
    "definitions",
    "patternProperties",
    "dependentSchemas",
];

/// `None`: the model answers with text.
pub(super) fn output_config(format: Option<&ResponseFormat>) -> Result<Option<Value>> {
    let (name, schema, description) = match format {
        None | Some(ResponseFormat::Text) => return Ok(None),
        Some(ResponseFormat::JsonObject) => {
            let text = "Bedrock has no form for JSON without a schema. Use a JSON schema as the response format.";
            return Err(wrong(text));
        }
        Some(ResponseFormat::JsonSchema(format)) => (
            Some(format.name.as_str()),
            Value::clone(&format.schema),
            format.description.as_deref(),
        ),
        Some(ResponseFormat::Other(map)) => open(map)?,
    };
    let mut schema = match schema {
        // A schema can be JSON text already.
        Value::String(text) => serde_json::from_str(&text).map_err(|error| {
            wrong("The schema of the response format is not valid JSON.").with_source(error)
        })?,
        schema => schema,
    };
    close(&mut schema);
    let mut out = json!({"name": self::name(name), "schema": schema.to_string()});
    let description = description.map(str::trim);
    if let (Some(description), Value::Object(out)) =
        (description.filter(|text| !text.is_empty()), &mut out)
    {
        out.insert("description".to_owned(), description.into());
    }
    Ok(Some(json!({
        "textFormat": {"type": "json_schema", "structure": {"jsonSchema": out}},
    })))
}

type Named<'a> = (Option<&'a str>, Value, Option<&'a str>);

/// The form of Chat Completions, its inner part, or only a schema.
fn open(map: &JsonMap) -> Result<Named<'_>> {
    let inner = match map.get("json_schema") {
        Some(Value::Object(inner)) => inner,
        Some(_) => return Err(wrong("json_schema must be a mapping.")),
        None if map.contains_key("schema") => map,
        None => {
            tracing::warn!(
                "response_format dict has no 'json_schema' or 'schema' key; treating entire dict as raw JSON schema."
            );
            let name = map.get("title").and_then(Value::as_str);
            return Ok((name, map.clone().into(), None));
        }
    };
    let text = |key: &str| inner.get(key).and_then(Value::as_str);
    let schema = inner.get("schema").cloned();
    let schema = schema.unwrap_or_else(|| JsonMap::new().into());
    Ok((text("name"), schema, text("description")))
}

/// The service follows a schema only when each object says that it has no other fields.
///
/// It goes only into schemas: a field of the program can have the name `properties`, and a default value can look like a schema.
fn close(schema: &mut Value) {
    let Value::Object(map) = schema else {
        return;
    };
    let is_object = match map.get("type") {
        Some(Value::String(kind)) => kind == "object",
        Some(Value::Array(kinds)) => kinds.iter().any(|kind| kind == "object"),
        _ => map.contains_key("properties"),
    };
    let is_open = matches!(
        map.get("additionalProperties"),
        None | Some(Value::Null | Value::Bool(true))
    );
    if is_object && is_open {
        map.insert("additionalProperties".to_owned(), false.into());
    }
    for (key, value) in map {
        let key = key.as_str();
        match value {
            Value::Object(inner) if MAPS.contains(&key) => inner.values_mut().for_each(close),
            Value::Object(_) if ONE.contains(&key) => close(value),
            Value::Array(inner) if LISTS.contains(&key) => inner.iter_mut().for_each(close),
            _ => {}
        }
    }
}

/// The service takes only letters, digits, hyphens and underscores. The name of a generic type can have others.
fn name(name: Option<&str>) -> String {
    let is_good = |letter: char| letter.is_ascii_alphanumeric() || matches!(letter, '-' | '_');
    let letters = name.unwrap_or_default().chars().take(LONGEST_NAME);
    let name: String = letters
        .map(|letter| if is_good(letter) { letter } else { '_' })
        .collect();
    if name.is_empty() {
        DEFAULT_NAME.to_owned()
    } else {
        name
    }
}

fn wrong(text: &str) -> Error {
    Error::new(ErrorKind::InvalidValue, text)
}
