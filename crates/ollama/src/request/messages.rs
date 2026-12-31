//! Messages of the framework become messages of Ollama.

use std::collections::{HashMap, VecDeque};

use agent_framework_core::types::{
    Content, ContentKind, FunctionResult, Letters, Message, Result, Role, spaced_json,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use super::wrong;

/// The framework ids and the names of the calls without a result, by the id of the provider. An id can come again later in a
/// conversation, and also in the same answer.
type Open<'a> = HashMap<&'a str, VecDeque<(Option<&'a str>, &'a str)>>;

pub(super) fn write<'a>(
    instructions: Option<String>,
    messages: impl Iterator<Item = &'a Message>,
) -> Result<Vec<Value>> {
    let system = |text: String| json!({"role": "system", "content": text});
    let mut out: Vec<_> = instructions.map(system).into_iter().collect();
    let mut open = Open::new();
    for message in messages {
        for call in message
            .contents
            .iter()
            .filter_map(Content::as_function_call)
        {
            let calls = open.entry(&call.call_id).or_default();
            calls.push_back((call.id.as_deref(), &call.name));
        }
        match message.role.as_str() {
            "system" | "developer" => out.push(system(message.text())),
            "user" => out.push(user(message)?),
            "assistant" => out.push(assistant(message)),
            "tool" => {
                let results = message.contents.iter();
                let results = results.filter_map(Content::as_function_result);
                out.extend(results.map(|result| tool(result, &mut open)));
            }
            other => return Err(wrong(&format!("Ollama has no role '{other}'."))),
        }
    }
    Ok(out)
}

fn user(message: &Message) -> Result<Value> {
    let mut images = Vec::new();
    let mut has_text = false;
    let mut left_out = None;
    for content in &message.contents {
        match &content.kind {
            ContentKind::Text(_) => has_text = true,
            ContentKind::Data(file) => {
                if !matches!(content.has_top_level_media_type("image"), Ok(true)) {
                    return Err(wrong(
                        "Only image data content is supported for user messages in Ollama.",
                    ));
                }
                images.push(image(&file.uri)?);
            }
            _ => left_out = Some(content.type_name()),
        }
    }
    if !has_text && images.is_empty() {
        return Err(wrong(
            "Ollama connector currently only supports user messages with TextContent or DataContent.",
        ));
    }
    if let Some(content) = left_out {
        // Safe in a log: `content` is the name of a type.
        tracing::warn!(
            content,
            "Ollama does not get this content of a user message"
        );
    }
    let mut out = json!({"role": Role::USER.as_str(), "content": message.text()});
    if let Some(out) = out.as_object_mut()
        && !images.is_empty()
    {
        out.insert("images".to_owned(), images.into());
    }
    Ok(out)
}

/// The data of an image as base64.
fn image(uri: &str) -> Result<&str> {
    let form = "Ollama image content must be a base64-encoded data:image URI.";
    let uri = uri.strip_prefix("data:").ok_or_else(|| wrong(form))?;
    let (head, data) = uri.split_once(',').ok_or_else(|| wrong(form))?;
    let mut head = head.split(';');
    let is_image = head.next().is_some_and(|media_type| {
        let start = media_type.get(..6);
        start.is_some_and(|start| start.eq_ignore_ascii_case("image/"))
    });
    let is_base64 = head.next_back() == Some("base64");
    if !is_image || !is_base64 || !head.all(|parameter| parameter.contains('=')) || data.is_empty()
    {
        return Err(wrong(form));
    }
    match STANDARD.decode(data) {
        Ok(_) => Ok(data),
        Err(error) => {
            let text = "Ollama image content contains invalid base64 data.";
            Err(wrong(text).with_source(error))
        }
    }
}

fn assistant(message: &Message) -> Value {
    let mut out = json!({"role": Role::ASSISTANT.as_str(), "content": message.text()});
    let contents = message.contents.iter();
    let thoughts = contents.filter_map(|content| content.as_reasoning()?.text.as_deref());
    let thoughts: String = thoughts.collect();
    let calls = message.contents.iter();
    let calls = calls.filter_map(Content::as_function_call);
    let call = |call: &agent_framework_core::types::FunctionCall| json!({"function": {"name": call.name, "arguments": call.arguments_map()}});
    let calls: Vec<_> = calls.map(call).collect();
    if let Some(out) = out.as_object_mut() {
        if !thoughts.is_empty() {
            out.insert("thinking".to_owned(), thoughts.into());
        }
        if !calls.is_empty() {
            out.insert("tool_calls".to_owned(), calls.into());
        }
    }
    out
}

/// Ollama knows a result by the name of its tool and not by an id. So the result gets the name of its call:
/// the one with its framework id, else the oldest open one with its id.
fn tool<'a>(result: &'a FunctionResult, open: &mut Open<'a>) -> Value {
    let call = open.get_mut(result.call_id.as_str()).and_then(|calls| {
        let own = result.id.as_deref();
        let exact = calls.iter().position(|(id, _)| id.is_some() && *id == own);
        calls.remove(exact.unwrap_or_default())
    });
    let name = call.map_or("", |(_, name)| name);
    json!({"role": Role::TOOL.as_str(), "content": text(result), "tool_name": name})
}

fn text(result: &FunctionResult) -> String {
    let items = result.items.as_deref().unwrap_or_default();
    if items.is_empty() {
        return match &result.result {
            None | Some(Value::Null) => String::new(),
            Some(Value::String(text)) => text.clone(),
            Some(other) => spaced_json(other, Letters::Unicode, false),
        };
    }
    if items.iter().any(|item| item.as_media().is_some()) {
        tracing::warn!(
            "Ollama does not support rich content (images, audio) in tool results. Rich content items will be omitted."
        );
    }
    let texts: Vec<_> = items.iter().filter_map(Content::as_text).collect();
    texts.join("\n")
}
