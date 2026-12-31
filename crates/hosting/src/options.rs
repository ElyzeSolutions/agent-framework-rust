//! Reads options of a run from JSON, as a request in the form of OpenAI or a call of a tool has them.

use std::collections::BTreeMap;
use std::sync::Arc;

use agent_framework_core::types::JsonMap;
use agent_framework_core::{
    ChatOptions, JsonSchemaFormat, ResponseFormat, Tool, ToolChoice, ToolMode,
};
use serde_json::{Value, json};

type Read<T> = Result<T, &'static str>;

/// Puts one option of a request in its place. The names are the ones of the framework, for example `max_tokens`. An option that the
/// framework has no field for goes to the model as it is.
///
/// A server that lets a caller write an option decides itself which names it takes: `tools` and `model` can change what a run may do.
///
/// # Errors
///
/// The value has a wrong form. The text says what it must be, and nothing about the value: `must be a string`.
pub fn set_option(
    options: &mut ChatOptions,
    name: &str,
    value: &Value,
) -> Result<(), &'static str> {
    match name {
        "model" => options.model = Some(text(value)?),
        "instructions" => options.instructions = Some(text(value)?.into()),
        "user" => options.user = Some(text(value)?),
        "store" => options.store = Some(flag(value)?),
        "allow_multiple_tool_calls" => options.allow_multiple_tool_calls = Some(flag(value)?),
        "temperature" => options.temperature = Some(number(value)?),
        "top_p" => options.top_p = Some(number(value)?),
        "frequency_penalty" => options.frequency_penalty = Some(number(value)?),
        "presence_penalty" => options.presence_penalty = Some(number(value)?),
        "seed" => options.seed = Some(whole(value).ok_or("must be a whole number")?),
        "max_tokens" => {
            let count = whole(value).and_then(|count| u32::try_from(count).ok());
            let count = count.filter(|count| *count > 0);
            options.max_tokens = Some(count.ok_or("must be a positive whole number")?);
        }
        "stop" => options.stop = Some(stops(value)?),
        "metadata" => options.metadata.clone_from(map(value)?),
        "logit_bias" => {
            let pairs = map(value)?.iter();
            let pairs = pairs.map(|(token, bias)| Ok((token.clone(), number(bias)?)));
            options.logit_bias = pairs.collect::<Read<BTreeMap<_, _>>>()?;
        }
        "tools" => {
            let tools = value.as_array().ok_or("must be a list")?;
            options.tools = tools.iter().map(caller_tool).collect::<Read<_>>()?;
        }
        "tool_choice" => match tool_choice(value) {
            Some(choice) => options.tool_choice = Some(choice),
            None => keep(options, name, value),
        },
        "response_format" => match response_format(value) {
            Some(format) => options.response_format = Some(format),
            None => return Err("has a form that is not known"),
        },
        _ => keep(options, name, value),
    }
    Ok(())
}

fn keep(options: &mut ChatOptions, name: &str, value: &Value) {
    options.extra.insert(name.to_owned(), value.clone());
}

fn text(value: &Value) -> Read<String> {
    value.as_str().map(str::to_owned).ok_or("must be a string")
}

fn flag(value: &Value) -> Read<bool> {
    value.as_bool().ok_or("must be true or false")
}

fn number(value: &Value) -> Read<f64> {
    value.as_f64().ok_or("must be a number")
}

/// JSON has one kind of number, so `3.0` is a whole number too.
fn whole(value: &Value) -> Option<i64> {
    value.as_i64().or_else(|| {
        let number = value.as_f64().filter(|number| number.fract() == 0.0)?;
        format!("{number:.0}").parse().ok()
    })
}

fn map(value: &Value) -> Read<&JsonMap> {
    value.as_object().ok_or("must be an object")
}

fn stops(value: &Value) -> Read<Vec<String>> {
    const WRONG: &str = "must be a string or a list of strings";
    if let Some(stop) = value.as_str() {
        return Ok(vec![stop.to_owned()]);
    }
    let stops = value.as_array().ok_or(WRONG)?.iter();
    stops
        .map(|stop| stop.as_str().map(str::to_owned).ok_or(WRONG))
        .collect()
}

/// The name of a function in the form of the APIs of OpenAI. `None`: this is no function, but a tool that the service runs.
#[must_use]
pub fn function_name(json: &Value) -> Option<&str> {
    json.get("type").filter(|kind| *kind == "function")?;
    let name = json.get("function").unwrap_or(json).get("name")?.as_str();
    name.filter(|name| !name.is_empty())
}

/// A tool of the caller. A function becomes a declaration: the caller runs it, never the server. Other tools go to the model as they are.
///
/// # Errors
///
/// The value is no object.
pub fn caller_tool(json: &Value) -> Result<Tool, &'static str> {
    let fields = json.as_object().ok_or("must be a list of objects")?;
    // Chat Completions puts the function one level deeper.
    let function = fields.get("function").and_then(Value::as_object);
    let function = function.unwrap_or(fields);
    let Some(name) = function_name(json) else {
        return Ok(Tool::service(fields.clone()));
    };
    let description = function.get("description").and_then(Value::as_str);
    let schema = function
        .get("parameters")
        .filter(|schema| schema.is_object());
    let schema = schema
        .cloned()
        .unwrap_or_else(|| json!({"type": "object", "properties": {}}));
    let tool = Tool::declaration(name, description.unwrap_or_default(), schema);
    let strict = function.get("strict").and_then(Value::as_bool);
    Ok(match strict {
        Some(strict) => tool.with_property("strict", strict),
        None => tool,
    })
}

/// Whether a choice of a tool has a form that the APIs of OpenAI have.
#[must_use]
pub fn is_tool_choice(value: &Value) -> bool {
    tool_choice(value).is_some()
}

/// `None` for a choice that the framework has no word for.
fn tool_choice(value: &Value) -> Option<ToolChoice> {
    let mode = |name: Option<&str>| match name? {
        "auto" => Some(ToolChoice::AUTO),
        "none" => Some(ToolChoice::NONE),
        "required" => Some(ToolChoice::REQUIRED),
        _ => None,
    };
    let Some(fields) = value.as_object() else {
        return mode(value.as_str());
    };
    let text = |key: &str| fields.get(key).and_then(Value::as_str);
    match text("type")? {
        "function" | "custom" => {
            let inner = fields.get("function").or_else(|| fields.get("custom"));
            let inner = inner.and_then(|inner| inner.get("name")?.as_str());
            let name = text("name").or(inner).filter(|name| !name.is_empty())?;
            Some(ToolChoice::function(name))
        }
        "allowed_tools" => {
            let list = fields.get("allowed_tools").unwrap_or(value);
            let choice = mode(list.get("mode").and_then(Value::as_str))?;
            let names = list.get("tools")?.as_array()?.iter().filter_map(|tool| {
                let inner = tool.get("function").unwrap_or(tool);
                inner.get("name")?.as_str()
            });
            (choice.mode != ToolMode::None).then(|| choice.only(names))
        }
        _ => None,
    }
}

fn response_format(value: &Value) -> Option<ResponseFormat> {
    Some(match value.get("type")?.as_str()? {
        "text" => ResponseFormat::Text,
        "json_object" => ResponseFormat::JsonObject,
        "json_schema" => {
            let format = value.get("json_schema").unwrap_or(value);
            let text = |key: &str| format.get(key).and_then(Value::as_str).map(str::to_owned);
            ResponseFormat::JsonSchema(JsonSchemaFormat {
                name: text("name")?,
                schema: Arc::new(format.get("schema")?.clone()),
                strict: format
                    .get("strict")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                description: text("description"),
            })
        }
        _ => return None,
    })
}
