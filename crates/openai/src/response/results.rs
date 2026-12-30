//! Results of tools that the service ran for a function call.

use std::sync::Arc;

use agent_framework_core::types::{Content, FunctionResult, HostedFile, Letters, spaced_json};
use base64::Engine as _;
use base64::alphabet;
use base64::engine::general_purpose::{GeneralPurpose, GeneralPurposeConfig};
use serde_json::Value;

use super::json::{Fields, Props, raw};
use super::media_types;

/// Some encoders leave bits after the last byte. They mean nothing, and Python takes them too.
const BASE64: GeneralPurpose = GeneralPurpose::new(
    &alphabet::STANDARD,
    GeneralPurposeConfig::new().with_decode_allow_trailing_bits(true),
);

/// The result in a `function_call_output`. There is none while the tool works, and none for a result without a call.
pub(super) fn function_result(item: &Arc<Value>) -> Option<Content> {
    let output = item
        .field("output")
        .filter(|_| item.text("status") != Some("in_progress"))?;
    let Some(call_id) = item.filled("call_id") else {
        tracing::debug!("a result without a call id is left out");
        return None;
    };
    let mut content = match output {
        Value::String(text) => Content::function_result(call_id, text.as_str()),
        Value::Array(parts) => {
            let parts = parts.iter().map(|part| {
                // A part of an unknown form stays as text. A result must not fail an answer.
                output_part(part).unwrap_or_else(|| json_text(part))
            });
            FunctionResult::new(call_id, parts.collect()).into()
        }
        other => FunctionResult::new(call_id, vec![json_text(other)]).into(),
    };
    if let Some(result) = content.as_function_result_mut() {
        result.status = item.status();
    }
    content.additional_properties = Props::default()
        .both("item_type", item.kind())
        .both("item_id", item.filled("id"))
        .both("name", item.filled("name"))
        .flat("status", item.text("status"))
        .build();
    content.raw = raw(item);
    Some(content)
}

fn json_text(part: &Value) -> Content {
    Content::text(spaced_json(part, Letters::Ascii, false))
}

/// Reads one part by its fields and not by its type. So a new type with a known field still works.
fn output_part(part: &Value) -> Option<Content> {
    let kind = part.kind();
    if kind == "input_text"
        && let Some(text) = part.text("text")
    {
        return Some(Content::text(text));
    }
    let name = part.filled("filename");
    let mut content =
        if let Some(address) = part.filled("image_url").or_else(|| part.filled("file_url")) {
            let is_data = address
                .get(..5)
                .is_some_and(|scheme| scheme.eq_ignore_ascii_case("data:"));
            // A `data:` address names its type itself.
            let media_type = (!is_data).then_some(address);
            let media_type = media_type.and_then(media_types::of_address);
            let mut content = Content::uri(address, media_type).ok()?;
            if let Some(media) = content.as_media_mut() {
                media.name = name.map(str::to_owned);
            }
            content
        } else if let Some(file_id) = part.filled("file_id") {
            HostedFile {
                file_id: file_id.to_owned(),
                media_type: name.and_then(media_types::of_name).map(str::to_owned),
                name: name.map(str::to_owned),
            }
            .into()
        } else {
            let data = part.text("file_data")?;
            let data = match data.strip_prefix("data:") {
                Some(address) => address.split_once(',')?.1,
                None => data,
            };
            let bytes = BASE64.decode(data).ok()?;
            let media_type = name.and_then(media_types::of_name);
            Content::data(bytes, media_type.unwrap_or("application/octet-stream"))
        };
    let kind = Some(kind).filter(|kind| matches!(*kind, "input_image" | "input_file"));
    let detail = part.field("detail");
    content.additional_properties = Props::default()
        .ours("image_detail", detail.cloned())
        .flat("detail", detail.cloned())
        .ours("content_type", kind)
        .flat("openai_content_type", kind)
        .flat("filename", name)
        .build();
    Some(content)
}
