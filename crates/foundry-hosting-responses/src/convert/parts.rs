//! The parts of a message: texts, images and files.

use agent_framework_core::types::{Content, ContentKind, JsonMap, Message, ReasoningContent, Role};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use super::{computer, filled, kind_of, needed, objects, text};
use crate::failure::{Failure, Result};

const LARGEST_FILE: usize = 50 * 1024 * 1024;

pub(super) fn message(item: &JsonMap) -> Result<Message> {
    let is_output = kind_of(item) == "output_message";
    let contents = match item.get("content") {
        Some(Value::String(text)) => vec![Content::text(text.as_str())],
        _ => objects(item, "content")?
            .map(|item| part(item?, is_output))
            .collect::<Result<_>>()?,
    };
    Ok(Message::new(
        Role::from(needed(item, "role")?.to_owned()),
        contents,
    ))
}

/// One part of a message of a caller.
pub(crate) fn input_part(input: &JsonMap) -> Result<Content> {
    part(input, false)
}

fn part(part: &JsonMap, is_output: bool) -> Result<Content> {
    match kind_of(part) {
        "output_text" => Ok(Content::text(needed(part, "text")?)),
        "refusal" => Ok(Content::text(needed(part, "refusal")?)
            .with_property("core", json!({"model_output_kind": "refusal"}))
            .with_property("model_output_kind", "refusal")),
        kind if is_output => Err(unknown("OutputMessageContent", kind)),
        "input_text" | "text" | "summary_text" => Ok(Content::text(needed(part, "text")?)),
        "reasoning_text" => Ok(Content::reasoning(needed(part, "text")?)),
        "input_image" => image(part)?.ok_or_else(|| unknown("MessageContent", "input_image")),
        "input_file" => file(part)?.ok_or_else(|| unknown("MessageContent", "input_file")),
        "computer_screenshot" => computer::screenshot(part),
        kind => Err(unknown("MessageContent", kind)),
    }
}

fn unknown(from: &str, kind: &str) -> Failure {
    let kind: String = kind.chars().take(64).collect();
    Failure::broken(format!("Unsupported {from} type: {kind}"))
}

fn image(part: &JsonMap) -> Result<Option<Content>> {
    let content = if let Some(url) = filled(part, "image_url") {
        let is_data = url.starts_with("data:");
        Content::uri(url, (!is_data).then_some("image/*"))?
    } else if let Some(id) = filled(part, "file_id") {
        Content::hosted_file(id)
    } else {
        return Ok(None);
    };
    let detail = text(part, "detail");
    let mut own = json!({"content_type": "input_image"});
    if let (Some(detail), Some(own)) = (detail, own.as_object_mut()) {
        own.insert("image_detail".to_owned(), json!(detail));
    }
    let content = content
        .with_property("openai", own)
        .with_property("openai_content_type", "input_image");
    Ok(Some(match detail {
        Some(detail) => content.with_property("detail", detail),
        None => content,
    }))
}

fn file(part: &JsonMap) -> Result<Option<Content>> {
    let name = text(part, "filename");
    let mut content = if let Some(url) = filled(part, "file_url") {
        Content::uri(url, None)?
    } else if let Some(id) = filled(part, "file_id") {
        Content::hosted_file(id)
    } else if let Some(data) = filled(part, "file_data") {
        check_file_size(data)?;
        if let Some(text) = text_file(data, name) {
            return Ok(Some(Content::text(text)));
        }
        Content::uri(data, None)?
    } else {
        return Ok(None);
    };
    match &mut content.kind {
        ContentKind::Uri(media) | ContentKind::Data(media) => media.name = name.map(str::to_owned),
        ContentKind::HostedFile(file) => file.name = name.map(str::to_owned),
        _ => {}
    }
    let content = content
        .with_property("openai", json!({"content_type": "input_file"}))
        .with_property("openai_content_type", "input_file");
    Ok(Some(match name {
        Some(name) => content.with_property("filename", name),
        None => content,
    }))
}

/// A file with text is a text for the model, because many models read no such files.
fn text_file(data: &str, name: Option<&str>) -> Option<String> {
    let (head, payload) = data.split_once(";base64,")?;
    if !head.strip_prefix("data:")?.starts_with("text/") {
        return None;
    }
    let bytes = STANDARD.decode(payload).ok();
    let Some(text) = bytes.and_then(|bytes| String::from_utf8(bytes).ok()) else {
        tracing::warn!("a text file is not UTF-8 and stays a file");
        return None;
    };
    Some(match name.filter(|name| !name.is_empty()) {
        Some(name) => format!("[File: {name}]\n{text}"),
        None => text,
    })
}

/// Refuses a file that is too large, without a copy of it.
pub(crate) fn check_file_size(data: &str) -> Result<()> {
    let size = match data.split_once(";base64,") {
        Some((_, payload)) => {
            let filling = payload
                .bytes()
                .rev()
                .take(2)
                .filter(|letter| *letter == b'=');
            (payload.len() / 4 * 3 + payload.len() % 4 * 3 / 4).saturating_sub(filling.count())
        }
        None => data.len(),
    };
    if size >= LARGEST_FILE {
        return Err(Failure::prompt("Each input file must be under 50 MB."));
    }
    Ok(())
}

/// The thoughts of a model. The part for the provider belongs to the first text.
pub(super) fn reasoning(item: &JsonMap) -> Result<Vec<Content>> {
    let id = needed(item, "id")?;
    let mut secret = text(item, "encrypted_content").map(str::to_owned);
    let mut one = |text: Option<&str>| -> Content {
        ReasoningContent {
            id: Some(id.to_owned()),
            text: text.map(str::to_owned),
            protected_data: secret.take(),
            ..ReasoningContent::default()
        }
        .into()
    };
    let texts = objects(item, "summary")?
        .map(|part| needed(part?, "text"))
        .collect::<Result<Vec<_>>>()?;
    if texts.is_empty() {
        return Ok(vec![one(None)]);
    }
    Ok(texts.into_iter().map(|text| one(Some(text))).collect())
}
