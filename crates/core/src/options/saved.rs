//! Options as JSON, for a program that keeps them.

use std::collections::BTreeMap;

use agent_framework_types::{ContinuationToken, Error, ErrorKind, JsonMap, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{ChatOptions, Instructions, JsonSchemaFormat, ResponseFormat, ToolChoice};

/// The fields have the names of the options in Python.
#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Saved {
    model: Option<String>,
    instructions: Option<Value>,
    tool_choice: Option<Value>,
    allow_multiple_tool_calls: Option<bool>,
    response_format: Option<JsonMap>,
    temperature: Option<f64>,
    top_p: Option<f64>,
    max_tokens: Option<u32>,
    stop: Option<Vec<String>>,
    seed: Option<i64>,
    logit_bias: BTreeMap<String, f64>,
    frequency_penalty: Option<f64>,
    presence_penalty: Option<f64>,
    metadata: JsonMap,
    user: Option<String>,
    store: Option<bool>,
    conversation_id: Option<String>,
    continuation_token: Option<ContinuationToken>,
    extra: JsonMap,
    additional_properties: JsonMap,
}

/// Runs a macro with the fields that are the same in both types.
macro_rules! same_fields {
    ($run:ident) => {
        $run! {
            model allow_multiple_tool_calls temperature top_p max_tokens stop seed logit_bias frequency_penalty presence_penalty
            metadata user store conversation_id continuation_token extra additional_properties
        }
    };
}

impl ChatOptions {
    /// The options as JSON, without the ones that say nothing. The tools are not in it: a program gives them again.
    ///
    /// `extra` is in it as it is, so a header with a credential is in it too. Take it out before you keep the JSON in an open place.
    ///
    /// # Errors
    ///
    /// A value has no JSON form.
    pub fn to_json(&self) -> Result<JsonMap> {
        // Without `..`, so that nobody forgets a new field.
        macro_rules! save {
            ($($name:ident)*) => {{
                let Self { $($name,)* instructions, tools: _, tool_choice, response_format } = self.clone();
                Saved {
                    $($name,)*
                    instructions: instructions.map(|instructions| match instructions {
                        Instructions::Text(text) => text.into(),
                        Instructions::Parts(parts) => parts.into(),
                    }),
                    tool_choice: tool_choice.map(|choice| choice.to_json()),
                    response_format: response_format.map(write_format),
                }
            }};
        }
        let saved = same_fields!(save);
        let Value::Object(mut map) = serde_json::to_value(saved)? else {
            return Ok(JsonMap::new());
        };
        let says_something = |value: &Value| match value {
            Value::Null => false,
            Value::Object(map) => !map.is_empty(),
            _ => true,
        };
        map.retain(|_, value| says_something(value));
        Ok(map)
    }

    /// Reads the JSON of [`to_json`](Self::to_json). The result has no tools.
    ///
    /// # Errors
    ///
    /// A value has the wrong type, or a name is not known. So a wrong name in a file is not lost without a word.
    pub fn from_json(json: JsonMap) -> Result<Self> {
        let saved: Saved = serde_json::from_value(Value::Object(json))?;
        macro_rules! read {
            ($($name:ident)*) => {{
                let Saved { $($name,)* instructions, tool_choice, response_format } = saved;
                Self {
                    $($name,)*
                    instructions: instructions.map(read_instructions).transpose()?,
                    tools: Vec::new(),
                    tool_choice: match tool_choice {
                        Some(choice) => ToolChoice::from_json(&choice)?,
                        None => None,
                    },
                    response_format: response_format.map(read_format).transpose()?,
                }
            }};
        }
        Ok(same_fields!(read))
    }
}

fn read_instructions(value: Value) -> Result<Instructions> {
    match value {
        Value::String(text) => Ok(Instructions::Text(text)),
        Value::Array(parts) => Ok(Instructions::Parts(parts)),
        _ => {
            let text = "'instructions' must be a text or a list of parts.";
            Err(Error::new(ErrorKind::Content, text))
        }
    }
}

/// The schema of an answer in the form that Python has for it in its options.
#[derive(Deserialize)]
struct SavedSchema {
    name: String,
    schema: Value,
    #[serde(default)]
    strict: bool,
    description: Option<String>,
}

fn write_format(format: ResponseFormat) -> JsonMap {
    let kind = |name: &str| JsonMap::from_iter([("type".to_owned(), name.into())]);
    match format {
        ResponseFormat::Text => kind("text"),
        ResponseFormat::JsonObject => kind("json_object"),
        ResponseFormat::JsonSchema(format) => {
            let mut map = kind("json_schema");
            let mut schema = json!({
                "name": format.name,
                "schema": *format.schema,
                "strict": format.strict,
            });
            if let (Some(text), Some(schema)) = (format.description, schema.as_object_mut()) {
                schema.insert("description".to_owned(), text.into());
            }
            map.insert("json_schema".to_owned(), schema);
            map
        }
        ResponseFormat::Other(form) => form,
    }
}

/// A form that is not one of the three is the one of a service.
fn read_format(mut map: JsonMap) -> Result<ResponseFormat> {
    let is_alone = map.len() == 1;
    match map.get("type").and_then(Value::as_str) {
        Some("text") if is_alone => Ok(ResponseFormat::Text),
        Some("json_object") if is_alone => Ok(ResponseFormat::JsonObject),
        Some("json_schema") if map.contains_key("json_schema") => {
            let schema = map.remove("json_schema").unwrap_or_default();
            let saved: SavedSchema = serde_json::from_value(schema)?;
            Ok(ResponseFormat::JsonSchema(JsonSchemaFormat {
                name: saved.name,
                schema: crate::canonical_schema(saved.schema).into(),
                strict: saved.strict,
                description: saved.description,
            }))
        }
        _ => Ok(ResponseFormat::Other(map)),
    }
}
