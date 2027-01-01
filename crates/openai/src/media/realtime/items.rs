//! The items of a live conversation, in both directions.

use std::sync::Arc;

use agent_framework_core::types::{Content, ContentKind, Error, ErrorKind, Raw, Result, Role};
use agent_framework_media::realtime::RealtimeItem;
use base64::Engine as _;
use base64::prelude::BASE64_STANDARD;
use serde_json::Value;

use crate::media::connection::wrong;
use crate::request::calls::{arguments, result};
use crate::request::item::Item;
use crate::response::calls;
use crate::response::json::Fields as _;

pub(super) fn unknown(what: &str) -> Error {
    let text = format!("{what} has nothing that a live session can take.");
    Error::new(ErrorKind::InvalidValue, text)
}

/// An item as the service wants it.
pub(super) fn write(item: &RealtimeItem) -> Result<Value> {
    let [only] = item.contents.as_slice() else {
        return message(item);
    };
    let written = match &only.kind {
        ContentKind::FunctionResult(body) => {
            return result(only, body, false);
        }
        ContentKind::FunctionCall(call) => Item::new("function_call")
            .maybe("id", item.id.as_deref())
            .with("call_id", call.call_id.as_str())
            .with("name", call.name.as_str())
            .with("arguments", arguments(call.arguments.as_ref())),
        ContentKind::ApprovalResponse(answer) => Item::new("mcp_approval_response")
            .maybe("id", item.id.as_deref())
            .with("approval_request_id", answer.id.as_str())
            .with("approve", answer.approved),
        _ => return message(item),
    };
    Ok(written.into())
}

fn message(item: &RealtimeItem) -> Result<Value> {
    let role = item.role.as_ref().unwrap_or(&Role::USER);
    let is_model = *role == Role::ASSISTANT;
    let parts = item.contents.iter().map(|content| part(content, is_model));
    let parts: Vec<_> = parts.collect::<Result<_>>()?;
    if parts.is_empty() {
        return Err(unknown("The item"));
    }
    let message = Item::new("message")
        .maybe("id", item.id.as_deref())
        .with("role", role.as_str())
        .with("content", parts);
    Ok(message.into())
}

fn part(content: &Content, is_model: bool) -> Result<Value> {
    if let Some(text) = content.as_text() {
        let kind = if is_model {
            "output_text"
        } else {
            "input_text"
        };
        return Ok(Item::new(kind).with("text", text).into());
    }
    let media = content.as_media().ok_or_else(|| {
        let text = format!(
            "A content of the type '{}' cannot be a part of a message in a live session. A call, a result or an approval needs an item \
             of its own.",
            content.type_name()
        );
        wrong(text)
    })?;
    if content.has_top_level_media_type("image")? {
        let image = Item::new("input_image").with("image_url", media.uri.as_str());
        return Ok(image.into());
    }
    let kind = if is_model {
        "output_audio"
    } else {
        "input_audio"
    };
    Ok(Item::new(kind).with("audio", sound(content)?).into())
}

/// The sound as the service wants it. An address is of no use to it.
pub(super) fn sound(content: &Content) -> Result<String> {
    if !content.has_top_level_media_type("audio")? {
        return Err(wrong("Only sound can go into the audio of a live session."));
    }
    let bytes = content.bytes()?;
    let bytes = bytes.ok_or_else(|| wrong("The sound must have its bytes inside."))?;
    Ok(BASE64_STANDARD.encode(bytes))
}

/// The media types of the sound in an item. The service says them only for the session and for a response.
pub(super) struct Sounds {
    /// Of the person.
    pub(super) input: String,
    /// Of the model.
    pub(super) output: String,
}

/// An item of the service. `None` is an item that this version does not know.
pub(super) fn read(item: &Value, sounds: &Sounds) -> Option<RealtimeItem> {
    let shared = Arc::new(item.clone());
    let contents = match item.kind() {
        "message" => {
            let parts = item.list("content").iter();
            parts.flat_map(|part| read_part(part, sounds)).collect()
        }
        "function_call" => vec![calls::function_call(&shared, None)],
        "function_call_output" => {
            let (id, output) = (item.text("call_id"), item.text("output"));
            let (id, output) = (id.unwrap_or_default(), output.unwrap_or_default());
            vec![Content::function_result(id, output)]
        }
        "mcp_call" => mcp_call(item, &shared),
        "mcp_approval_request" => vec![calls::approval_request(&shared)],
        "mcp_list_tools" => Vec::new(),
        _ => return None,
    };
    let role = item.filled("role").map(|role| Role::from(role.to_owned()));
    Some(RealtimeItem {
        id: item.name("id"),
        role,
        contents,
        raw: Raw::shared(shared as _),
    })
}

/// A call of the service, with its result when it is there. The person sees why a tool failed.
fn mcp_call(item: &Value, shared: &Arc<Value>) -> Vec<Content> {
    let error = item.field("error").map(|error| {
        let text = error.filled("message").unwrap_or("The tool failed.");
        Content::mcp_result(item.item_or_call_id(), Content::error(text))
    });
    let output = item.field("output").map(|_| calls::mcp_result(shared));
    let result = error.or(output);
    [calls::mcp_call(shared)]
        .into_iter()
        .chain(result)
        .collect()
}

fn read_part(part: &Value, sounds: &Sounds) -> Vec<Content> {
    let media_type = if part.kind() == "input_audio" {
        &sounds.input
    } else {
        &sounds.output
    };
    let sound = part.filled("audio");
    let sound = sound.and_then(|sound| audio(sound, media_type));
    match part.kind() {
        "input_text" | "output_text" | "text" => {
            let text = part.text("text");
            text.map(Content::text).into_iter().collect()
        }
        "input_audio" | "output_audio" | "audio" => {
            let words = part.filled("transcript").map(Content::text);
            words.into_iter().chain(sound).collect()
        }
        "input_image" => {
            let address = part.filled("image_url");
            let image = address.and_then(|address| Content::uri(address, Some("image/*")).ok());
            image.into_iter().collect()
        }
        _ => Vec::new(),
    }
}

/// Sound of the service.
pub(super) fn audio(base64: &str, media_type: &str) -> Option<Content> {
    Content::uri(format!("data:{media_type};base64,{base64}"), None).ok()
}
