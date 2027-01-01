//! The `messages` of a request.

use agent_framework_core::types::{Content, FunctionCall, JsonMap, Message, Role};
use agent_framework_hosting::HostResult;
use serde_json::{Value, json};

use crate::input::{file_of_type, file_with_data, filled, reason, set_name, wrong};
use crate::media::{type_of_name, type_of_sound};

/// Turns the `messages` of a request into messages of the framework.
///
/// The calls of an earlier answer and what the caller's tools gave belong to the conversation, so they come along.
///
/// Each role stays as it is, also `system` and `developer`. [`chat_completions_to_run`](super::chat_completions_to_run) leaves these two out.
///
/// # Errors
///
/// The list is empty or a message has a form that the API does not have. The error is for the caller.
pub fn messages_from_chat_completions(messages: &Value) -> HostResult<Vec<Message>> {
    let messages = messages.as_array().filter(|messages| !messages.is_empty());
    let messages = messages.ok_or_else(|| wrong("`messages` must be a non-empty list"))?;
    // The oldest form of a call has no id. The answer to it comes right after it.
    let mut calls_without_id = 0_usize;
    let messages = messages.iter().map(|message| {
        let fields = message.as_object();
        let fields = fields.ok_or_else(|| wrong("each message must be an object"))?;
        if is_given(fields, "function_call") {
            calls_without_id += 1;
        }
        read(fields, &format!("call_{calls_without_id}"))
    });
    messages.collect()
}

fn is_given(fields: &JsonMap, key: &str) -> bool {
    fields.get(key).is_some_and(|value| !value.is_null())
}

fn read(fields: &JsonMap, missing_id: &str) -> HostResult<Message> {
    let role = match fields.get("role").and_then(Value::as_str) {
        Some("user") => Role::USER,
        Some("assistant") => Role::ASSISTANT,
        Some("system") => Role::SYSTEM,
        Some("tool") => return tool_result(fields),
        Some("developer") => Role::from("developer"),
        Some("function") => {
            let text = text_of(fields.get("content"))?;
            let result = Content::function_result(missing_id, text.as_str());
            return Ok(Message::new(Role::from("function"), vec![result]));
        }
        _ => {
            let text = "message `role` must be one of `developer`, `system`, `user`, `assistant`, `tool`, or `function`";
            return Err(wrong(text));
        }
    };
    let mut contents = contents(fields.get("content"))?;
    if role == Role::ASSISTANT {
        if let Some(refusal) = fields.get("refusal").and_then(Value::as_str) {
            contents.push(refused(refusal));
        }
        add_calls(fields, missing_id, &mut contents)?;
    }
    if contents.is_empty() {
        return Err(wrong("message requires `content`"));
    }
    let mut message = Message::new(role, contents);
    let name = fields.get("name").and_then(Value::as_str);
    message.author_name = name.filter(|name| !name.is_empty()).map(str::to_owned);
    Ok(message)
}

fn contents(content: Option<&Value>) -> HostResult<Vec<Content>> {
    match content {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::String(text)) => Ok(vec![Content::text(text.as_str())]),
        Some(Value::Array(parts)) if parts.is_empty() => Ok(vec![Content::text("")]),
        Some(Value::Array(parts)) => parts.iter().map(part).collect(),
        Some(_) => Err(wrong("message `content` must be a string or a list")),
    }
}

fn refused(text: &str) -> Content {
    Content::text(text).with_property("model_output_kind", "refusal")
}

fn part(part: &Value) -> HostResult<Content> {
    let kind = part.get("type").and_then(Value::as_str);
    let inner = |key: &str| {
        let fields = part.get(key).and_then(Value::as_object);
        fields.ok_or_else(|| {
            wrong(format!(
                "a part of the type `{key}` needs the object `{key}`"
            ))
        })
    };
    let text = |key: &str| {
        let text = part.get(key).and_then(Value::as_str);
        text.ok_or_else(|| {
            wrong(format!(
                "a part of the type `{key}` needs the string `{key}`"
            ))
        })
    };
    match kind {
        Some("text") => Ok(Content::text(text("text")?)),
        Some("refusal") => Ok(refused(text("refusal")?)),
        Some("image_url") => image(inner("image_url")?),
        Some("input_audio") => audio(inner("input_audio")?),
        Some("file") => file(inner("file")?),
        other => {
            // The type is a word of the caller, so the answer shows only a short one.
            let name = other.filter(|name| name.len() <= 64).unwrap_or("?");
            let text = format!("Unsupported Chat Completions content type: '{name}'");
            Err(wrong(text))
        }
    }
}

fn image(image: &JsonMap) -> HostResult<Content> {
    let url = filled(image.get("url"), || {
        "image_url requires a non-empty string `url`".to_owned()
    })?;
    let content = if url.starts_with("data:") {
        file_of_type("image_url `url`", url, "image/*")?
    } else {
        let path = url.split(['?', '#']).next().unwrap_or_default();
        let kind = type_of_name(path).filter(|kind| kind.starts_with("image/"));
        let content = Content::uri(url, Some(kind.unwrap_or("image/*")));
        content
            .map_err(|error| wrong(format!("image_url `url` is not usable: {}", reason(&error))))?
    };
    Ok(match image.get("detail").and_then(Value::as_str) {
        Some(detail) => content
            .with_property("openai", json!({"image_detail": detail}))
            .with_property("detail", detail),
        None => content,
    })
}

fn audio(audio: &JsonMap) -> HostResult<Content> {
    let field = |key: &str| {
        let text = || format!("input_audio requires a non-empty string `{key}`");
        filled(audio.get(key), text)
    };
    let kind = type_of_sound(field("format")?);
    file_of_type("input_audio `data`", field("data")?, kind)
}

fn file(file: &JsonMap) -> HostResult<Content> {
    let name = file.get("filename").and_then(Value::as_str);
    let mut content = if is_given(file, "file_id") {
        let text = || "file `file_id` must be a non-empty string".to_owned();
        Content::hosted_file(filled(file.get("file_id"), text)?)
    } else {
        let text = || "file requires a non-empty string `file_id` or `file_data`".to_owned();
        let data = filled(file.get("file_data"), text)?;
        if data.starts_with("data:;") {
            file_of_type("file `file_data`", data, "application/octet-stream")?
        } else {
            file_with_data("file `file_data`", data, name)?
        }
    };
    set_name(&mut content, name);
    Ok(match name {
        Some(name) => content.with_property("filename", name),
        None => content,
    })
}

/// The calls of an earlier answer. They are only a record: nothing runs them again.
fn add_calls(fields: &JsonMap, missing_id: &str, contents: &mut Vec<Content>) -> HostResult<()> {
    let calls = match fields.get("tool_calls") {
        None | Some(Value::Null) => &[],
        Some(Value::Array(calls)) => calls.as_slice(),
        Some(_) => return Err(wrong("`tool_calls` must be a list")),
    };
    let mut add = |id: &str, call: Option<&Value>, input: &str| {
        let name = call.and_then(|call| call.get("name"));
        let name = filled(name, || {
            "a tool call requires a non-empty string `name`".to_owned()
        })?;
        let arguments = call.and_then(|call| call.get(input)?.as_str());
        let call = FunctionCall::new(id, name, arguments.unwrap_or_default());
        contents.push(call.into());
        Ok(())
    };
    for call in calls {
        let id = filled(call.get("id"), || {
            "a tool call requires a non-empty string `id`".to_owned()
        })?;
        match call.get("custom") {
            Some(custom) => add(id, Some(custom), "input")?,
            None => add(id, call.get("function"), "arguments")?,
        }
    }
    if is_given(fields, "function_call") {
        add(missing_id, fields.get("function_call"), "arguments")?;
    }
    Ok(())
}

/// What a tool of the caller gave.
fn tool_result(fields: &JsonMap) -> HostResult<Message> {
    let text = || "a message of a tool requires a non-empty string `tool_call_id`".to_owned();
    let id = filled(fields.get("tool_call_id"), text)?;
    let result = Content::function_result(id, text_of(fields.get("content"))?.as_str());
    Ok(Message::new(Role::TOOL, vec![result]))
}

fn text_of(content: Option<&Value>) -> HostResult<String> {
    let parts = contents(content)?;
    let texts = parts.iter().map(|part| {
        part.as_text()
            .ok_or_else(|| wrong("the content of a tool can only have texts"))
    });
    texts.collect()
}
