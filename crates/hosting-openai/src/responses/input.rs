//! The `input` of a request, as messages.

use agent_framework_core::types::{
    ApprovalResponse, Content, FunctionCall, JsonMap, Message, Role,
};
use agent_framework_hosting::HostResult;
use serde_json::{Value, json};

use crate::input::{file_of_type, file_with_data, filled, reason, set_name, wrong};
use crate::media::type_of_sound;

/// Turns the `input` of a request into messages: a text, or a list of parts and messages.
///
/// Parts without a message become one message of the user. The answers of the caller to a call (`function_call_output`) and to an
/// approval request (`mcp_approval_response`) are parts of a list too.
///
/// Each role stays as it is, also `system` and `developer`. [`responses_to_run`](super::responses_to_run) leaves these two out.
///
/// # Errors
///
/// The input is empty or has a form that the framework has no content for. The error is for the caller.
pub fn messages_from_responses_input(input: &Value) -> HostResult<Vec<Message>> {
    const EMPTY: &str = "`input` must be a non-empty string or list";
    let items = match input {
        Value::String(text) if !text.is_empty() => return Ok(vec![Message::user(text.as_str())]),
        Value::Array(items) if !items.is_empty() => items,
        _ => return Err(wrong(EMPTY)),
    };
    let mut messages = Vec::new();
    let mut loose = Vec::new();
    for item in items {
        let item = item
            .as_object()
            .ok_or_else(|| wrong("each `input` item must be an object"))?;
        let message = match item.get("type").and_then(Value::as_str) {
            Some("message") => message(item)?,
            // The type of a message can be left out.
            None if item.contains_key("role") && !item.contains_key("type") => message(item)?,
            Some("function_call") => function_call(item)?,
            Some("function_call_output") => function_result(item)?,
            Some("mcp_approval_response") => approval_response(item)?,
            // A caller can send back a whole answer. The step of a workflow in it is a note for a person, not for the agent.
            Some("executor_action") => continue,
            _ => {
                loose.push(part(item)?);
                continue;
            }
        };
        flush(&mut loose, &mut messages);
        messages.push(message);
    }
    flush(&mut loose, &mut messages);
    if messages.is_empty() {
        return Err(wrong(EMPTY));
    }
    Ok(messages)
}

fn flush(loose: &mut Vec<Content>, messages: &mut Vec<Message>) {
    if !loose.is_empty() {
        messages.push(Message::new(Role::USER, std::mem::take(loose)));
    }
}

fn message(item: &JsonMap) -> HostResult<Message> {
    let role = match item.get("role").and_then(Value::as_str) {
        Some("user") => Role::USER,
        Some("assistant") => Role::ASSISTANT,
        Some("system") => Role::SYSTEM,
        Some("developer") => Role::from("developer"),
        _ => {
            let text =
                "message `role` must be one of `user`, `assistant`, `system`, or `developer`";
            return Err(wrong(text));
        }
    };
    let content = item.get("content");
    let content = content.ok_or_else(|| wrong("message requires non-empty `content`"))?;
    let parts = match content {
        Value::String(text) if !text.is_empty() => vec![Content::text(text.as_str())],
        Value::Array(parts) if !parts.is_empty() => {
            let parts = parts.iter().map(|part_json| {
                let text = "each message `content` item must be an object";
                part(part_json.as_object().ok_or_else(|| wrong(text))?)
            });
            parts.collect::<HostResult<_>>()?
        }
        Value::String(_) | Value::Array(_) => {
            return Err(wrong("message `content` must not be empty"));
        }
        _ => return Err(wrong("message `content` must be a string or list")),
    };
    Ok(Message::new(role, parts))
}

/// One part of a message.
fn part(item: &JsonMap) -> HostResult<Content> {
    match item.get("type").and_then(Value::as_str) {
        Some(kind @ ("input_text" | "output_text" | "text")) => {
            let text = || format!("{kind} requires a non-empty string `text`");
            Ok(Content::text(filled(item.get("text"), text)?))
        }
        Some("refusal") => {
            let text = || "refusal requires a non-empty string `refusal`".to_owned();
            let refusal = filled(item.get("refusal"), text)?;
            Ok(Content::text(refusal)
                .with_property("core", json!({"model_output_kind": "refusal"}))
                .with_property("model_output_kind", "refusal"))
        }
        Some("input_image") => image(item),
        Some("input_file") => file(item),
        Some("input_audio") => audio(item),
        other => {
            // The type is a word of the caller, so the answer shows only a short one.
            let name = other.filter(|name| name.len() <= 64).unwrap_or("?");
            Err(wrong(format!(
                "Unsupported Responses input content type: '{name}'"
            )))
        }
    }
}

fn image(item: &JsonMap) -> HostResult<Content> {
    let given = |key: &str| item.get(key).filter(|value| !value.is_null());
    let url = given("image_url").map(|url| url.get("url").unwrap_or(url));
    let content = if let Some(id) = given("file_id").filter(|_| url.is_none()) {
        let text = || "input_image `file_id` must be a non-empty string".to_owned();
        Content::hosted_file(filled(Some(id), text)?)
    } else {
        let text = || "input_image requires a non-empty string `image_url`".to_owned();
        let url = filled(url, text)?;
        let is_picture = url.starts_with("data:image/");
        uri("image_url", url, (!is_picture).then_some("image/*"))?
    };
    let detail = item.get("detail").and_then(Value::as_str);
    let own = match detail {
        Some(detail) => json!({"content_type": "input_image", "image_detail": detail}),
        None => json!({"content_type": "input_image"}),
    };
    let content = content
        .with_property("openai", own)
        .with_property("openai_content_type", "input_image");
    Ok(match detail {
        Some(detail) => content.with_property("detail", detail),
        None => content,
    })
}

fn file(item: &JsonMap) -> HostResult<Content> {
    let given = |key: &str| item.get(key).filter(|value| !value.is_null());
    let text = |key: &str| format!("input_file `{key}` must be a non-empty string");
    let name = item.get("filename").and_then(Value::as_str);
    let mut content = if let Some(url) = given("file_url") {
        let url = filled(Some(url), || text("file_url"))?;
        uri(
            "file_url",
            url,
            item.get("mime_type").and_then(Value::as_str),
        )?
    } else if let Some(id) = given("file_id") {
        Content::hosted_file(filled(Some(id), || text("file_id"))?)
    } else if let Some(data) = given("file_data") {
        let data = filled(Some(data), || text("file_data"))?;
        file_with_data("input_file `file_data`", data, name)?
    } else {
        let text = "input_file requires a non-empty string `file_url`, `file_id`, or `file_data`";
        return Err(wrong(text));
    };
    set_name(&mut content, name);
    let content = content
        .with_property("openai", json!({"content_type": "input_file"}))
        .with_property("openai_content_type", "input_file");
    Ok(match name {
        Some(name) => content.with_property("filename", name),
        None => content,
    })
}

fn audio(item: &JsonMap) -> HostResult<Content> {
    let audio = item.get("input_audio");
    let field = |key: &str| {
        let value = audio
            .and_then(|audio| audio.get(key))
            .or_else(|| item.get(key));
        filled(value, || {
            format!("input_audio requires a non-empty string `{key}`")
        })
    };
    let (data, format) = (field("data")?, field("format")?);
    file_of_type("input_audio `data`", data, type_of_sound(format))
}

fn uri(field: &str, uri: &str, media_type: Option<&str>) -> HostResult<Content> {
    Content::uri(uri, media_type)
        .map_err(|error| wrong(format!("`{field}` is not usable: {}", reason(&error))))
}

/// A call from an older answer. The server that has the session knows it already; a caller without one sends it again.
fn function_call(item: &JsonMap) -> HostResult<Message> {
    let field = |key: &str| {
        let text = || format!("function_call requires a non-empty string `{key}`");
        filled(item.get(key), text)
    };
    let (call_id, name) = (field("call_id")?, field("name")?);
    let arguments = item.get("arguments").and_then(Value::as_str);
    let call = FunctionCall::new(call_id, name, arguments.unwrap_or_default());
    Ok(Message::new(Role::ASSISTANT, vec![call.into()]))
}

/// What a tool of the caller gave.
fn function_result(item: &JsonMap) -> HostResult<Message> {
    let text = || "function_call_output requires a non-empty string `call_id`".to_owned();
    let call_id = filled(item.get("call_id"), text)?;
    let result = match item.get("output") {
        Some(Value::String(text)) => Content::function_result(call_id, text.as_str()),
        Some(Value::Array(parts)) => {
            let parts = parts.iter().map(|part_json| {
                let text = "each function_call_output `output` item must be an object";
                part(part_json.as_object().ok_or_else(|| wrong(text))?)
            });
            Content::function_result(call_id, parts.collect::<HostResult<Vec<_>>>()?)
        }
        _ => {
            return Err(wrong(
                "function_call_output `output` must be a string or a list",
            ));
        }
    };
    Ok(Message::new(Role::TOOL, vec![result]))
}

/// The decision of a person about a call. The call itself comes from the session, never from the caller.
fn approval_response(item: &JsonMap) -> HostResult<Message> {
    let text =
        || "mcp_approval_response requires a non-empty string `approval_request_id`".to_owned();
    let id = filled(item.get("approval_request_id"), text)?.to_owned();
    let approved = item.get("approve").and_then(Value::as_bool);
    let approved =
        approved.ok_or_else(|| wrong("mcp_approval_response `approve` must be true or false"))?;
    let response = ApprovalResponse::new(id, approved);
    Ok(Message::new(Role::USER, vec![response.into()]))
}
