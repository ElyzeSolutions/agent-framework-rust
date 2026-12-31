//! The input of a workflow.

use agent_framework_core::types::{Content, JsonMap, Message, Result, Role};
use agent_framework_workflows::{DataType, DataValue};
use serde_json::Value;

use super::approvals::Approvals;
use super::messages::{is_message_list, read_messages};
use crate::entity::select_input_type;
use crate::json::Json as _;

/// The fields that can hold the text of a person, in the order in which they are tried.
const TEXT_FIELDS: [&str; 5] = ["text", "message", "content", "input", "data"];

/// Reads the input for a workflow whose first executor takes these types. The screen sends JSON in a text. The schema, if the program
/// gave one, says in which field a plain text belongs.
///
/// # Errors
///
/// A message has an unknown role, or no content that an agent understands.
pub fn read_workflow_input(
    input: &Value,
    kinds: &[DataType],
    schema: Option<&Value>,
) -> Result<DataValue> {
    let parsed = input.as_str().and_then(|text| {
        let parsed: Value = serde_json::from_str(text).ok()?;
        // `42` and `true` can be the words of a person, so their text stays.
        (parsed.is_object() || parsed.is_array() || parsed.is_string()).then_some(parsed)
    });
    let input = parsed.as_ref().unwrap_or(input);
    if let Value::Array(items) = input
        && is_message_list(input)
    {
        // An answer to a question of a workflow comes in another form, so no question is open here.
        let messages = read_messages(items, None, &Approvals::new())?;
        return Ok(fit_messages(messages, kinds));
    }
    Ok(match select_input_type(kinds) {
        Some(kind) => read_typed(input, &kind, schema),
        None => DataValue::json(input.clone()),
    })
}

fn is_message(kind: &DataType) -> bool {
    matches!(kind, DataType::Named(name) if name == "message")
}

/// Gives the messages in a form that the first executor takes.
fn fit_messages(mut messages: Vec<Message>, kinds: &[DataType]) -> DataValue {
    let fits = |kind: &DataType| kinds.is_empty() || kinds.iter().any(|known| kind.fits(known));
    if messages.len() == 1 && fits(&DataType::named("message")) {
        return messages
            .pop()
            .map_or_else(|| DataValue::list(Vec::new()), DataValue::new);
    }
    if !fits(&DataType::list(DataType::named("message"))) && fits(&DataType::named("string")) {
        let texts: Vec<String> = messages.iter().map(Message::text).collect();
        return DataValue::new(texts.join("\n"));
    }
    DataValue::new(messages)
}

/// Reads a value for one type. A value that does not fit stays as it is, and the workflow says what is wrong.
#[must_use]
pub fn read_typed(input: &Value, kind: &DataType, schema: Option<&Value>) -> DataValue {
    match kind {
        DataType::Named(name) => match name.as_ref() {
            "message" => match input {
                Value::Object(fields) => DataValue::new(old_message(fields)),
                other => DataValue::new(from_text(other)),
            },
            "string" | "integer" | "number" | "boolean" => read_simple(name, input),
            _ => read_object(input, schema),
        },
        DataType::List(item) if is_message(item) => read_list(input),
        _ => read_object(input, schema),
    }
}

/// The text of a value: a text as it is, all else as JSON.
fn as_text(value: &Value) -> String {
    value
        .as_str()
        .map_or_else(|| value.to_string(), str::to_owned)
}

fn from_text(value: &Value) -> Message {
    let text = as_text(value);
    // A message can come as JSON in a text.
    let fields = text
        .trim_start()
        .starts_with('{')
        .then(|| serde_json::from_str(&text));
    match fields {
        Some(Ok(fields)) => old_message(&fields),
        _ => Message::user(text),
    }
}

fn read_list(input: &Value) -> DataValue {
    match input {
        Value::Array(items) => {
            let is_known = |item: &Value| item.is_string() || item.is_object();
            if !items.iter().all(is_known) {
                return DataValue::new(vec![Message::user(input.to_string())]);
            }
            let messages = items.iter().map(|item| match item {
                Value::Object(fields) => old_message(fields),
                other => Message::user(as_text(other)),
            });
            DataValue::new(messages.collect::<Vec<_>>())
        }
        Value::Object(fields) => {
            let is_only_input = fields.len() == 1 && fields.contains_key("input");
            let is_message = fields.get("type").is_some_and(|kind| kind == "message");
            if is_message || fields.contains_key("role") || is_only_input {
                DataValue::new(vec![old_message(fields)])
            } else {
                // The input of a workflow that takes an object and also messages.
                DataValue::json(input.clone())
            }
        }
        other => DataValue::new(vec![Message::user(as_text(other))]),
    }
}

/// What a person can say. A call, its result or the answer to a question from a caller would look like the work of an agent, so it
/// becomes a text.
fn is_words(content: &Content) -> bool {
    use agent_framework_core::types::ContentKind as Kind;
    matches!(
        content.kind,
        Kind::Text(_) | Kind::Data(_) | Kind::Uri(_) | Kind::HostedFile(_)
    )
}

/// A message in the form of the framework, or in the older one with a text beside the role.
fn old_message(fields: &JsonMap) -> Message {
    let role = fields.get("role").and_then(Value::as_str).unwrap_or("user");
    let known = std::iter::once("contents").chain(TEXT_FIELDS);
    let found = known.into_iter().find_map(|name| fields.get(name));
    let read = |value: &Value| match value {
        Value::Object(content) => {
            let content = Content::from_json(content.clone()).ok().filter(is_words);
            let mut content = content.unwrap_or_else(|| Content::text(value.to_string()));
            // The framework keeps its own notes there and believes them.
            content.additional_properties.clear();
            content
        }
        other => Content::text(as_text(other)),
    };
    let contents: Vec<Content> = match found {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(all)) => all.iter().map(read).collect(),
        Some(one) => vec![read(one)],
    };
    let mut message = Message::new(Role::from(role.to_owned()), contents);
    let text = |name: &str| fields.get(name).and_then(Value::as_str).map(str::to_owned);
    message.author_name = text("author_name");
    message.message_id = text("message_id");
    message
}

fn read_simple(name: &str, input: &Value) -> DataValue {
    // The screen puts a simple value into a field `input`. One field with another name is the value too.
    let value = input.as_object().and_then(|fields| {
        let only = || fields.values().next().filter(|_| fields.len() == 1);
        fields.get("input").or_else(only)
    });
    let value = value.unwrap_or(input);
    let Value::String(text) = value else {
        return if name == "string" {
            DataValue::new(as_text(value))
        } else {
            DataValue::json(value.clone())
        };
    };
    let trimmed = text.trim();
    let number = match name {
        "integer" => trimmed.parse::<i64>().ok().map(Value::from),
        "number" => trimmed.parse::<f64>().ok().map(Value::from),
        "boolean" => {
            let yes = ["true", "1", "yes"];
            Some(yes.contains(&trimmed.to_lowercase().as_str()).into())
        }
        _ => None,
    };
    number.map_or_else(|| DataValue::new(text.clone()), DataValue::json)
}

/// The value for a type of the program.
fn read_object(input: &Value, schema: Option<&Value>) -> DataValue {
    let Value::String(text) = input else {
        return DataValue::json(input.clone());
    };
    let fields = schema.and_then(|schema| schema.at("properties").as_object());
    let field = fields.and_then(|fields| {
        let mut names = TEXT_FIELDS.iter();
        names.find(|name| fields.contains_key(**name))
    });
    DataValue::json(field.map_or_else(
        || input.clone(),
        |name| {
            Value::Object(JsonMap::from_iter([(
                (*name).to_owned(),
                text.clone().into(),
            )]))
        },
    ))
}
