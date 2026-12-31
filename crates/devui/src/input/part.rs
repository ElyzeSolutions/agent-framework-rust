//! One part of a message in the form of the service of OpenAI.

use agent_framework_core::types::{Content, HostedFile, JsonMap};
use serde_json::{Value, json};

use super::media::infer_media_type;
use crate::json::Json as _;

fn text<'a>(part: &'a Value, name: &str) -> Option<&'a str> {
    part.at(name).as_str().filter(|text| !text.is_empty())
}

/// Reads one part. A part that no agent understands gives nothing.
#[must_use]
pub fn read_part(part: &Value) -> Option<Content> {
    match part.at("type").as_str()? {
        "text" | "input_text" | "output_text" => part.at("text").as_str().map(Content::text),
        "refusal" => {
            let content = Content::text(part.at("refusal").as_str()?);
            let content = content.with_property("core", json!({ "model_output_kind": "refusal" }));
            Some(content.with_property("model_output_kind", "refusal"))
        }
        "input_image" => image(part),
        "input_file" => file(part),
        _ => None,
    }
}

fn image(part: &Value) -> Option<Content> {
    let detail = part.at("detail").as_str().unwrap_or("auto");
    let content = if let Some(url) = text(part, "image_url") {
        let kind = infer_media_type(None, Some(url), "image/png");
        Content::uri(url, Some(&kind)).ok()?
    } else {
        Content::hosted_file(text(part, "file_id")?)
    };
    let own = json!({ "content_type": "input_image", "image_detail": detail });
    let content = content.with_property("openai", own);
    let content = content.with_property("openai_content_type", "input_image");
    Some(content.with_property("detail", detail))
}

fn file(part: &Value) -> Option<Content> {
    const UNKNOWN: &str = "application/octet-stream";
    let name = text(part, "filename");
    let named = |content: Option<Content>| {
        let mut content = content?;
        if let Some(media) = content.as_media_mut() {
            media.name = name.map(str::to_owned);
        }
        Some(content)
    };
    let content = if let Some(data) = text(part, "file_data") {
        let kind = infer_media_type(name, Some(data), UNKNOWN);
        let uri = if data.starts_with("data:") {
            data.to_owned()
        } else {
            format!("data:{kind};base64,{data}")
        };
        named(Content::uri(uri, Some(&kind)).ok())?
    } else if let Some(url) = text(part, "file_url") {
        let kind = infer_media_type(name, Some(url), UNKNOWN);
        named(Content::uri(url, Some(&kind)).ok())?
    } else {
        Content::new(agent_framework_core::types::ContentKind::HostedFile(
            HostedFile {
                file_id: text(part, "file_id")?.to_owned(),
                media_type: Some(infer_media_type(name, None, UNKNOWN)),
                name: name.map(str::to_owned),
            },
        ))
    };
    let mut own = JsonMap::from_iter([("content_type".to_owned(), Value::from("input_file"))]);
    let detail = part.at("detail").as_str();
    if let Some(detail) = detail {
        own.insert("image_detail".to_owned(), detail.into());
    }
    let mut content = content.with_property("openai", Value::Object(own));
    content = content.with_property("openai_content_type", "input_file");
    for (key, value) in [("filename", name), ("detail", detail)] {
        if let Some(value) = value {
            content = content.with_property(key, value);
        }
    }
    Some(content)
}
