//! The contents of one message become blocks of the service.

use agent_framework_core::types::{
    Content, ContentKind, Message, OtherContent, Result, get_property,
};
use serde_json::Value;

use super::item::{Item, kind};
use super::{calls, marks, reasoning};
use crate::{BLOCK, NAMESPACE};

/// Writes the contents. What the service has no form for is left out.
pub(super) fn blocks(message: &Message) -> Result<Vec<Value>> {
    let mut blocks = Vec::with_capacity(message.contents.len());
    for content in &message.contents {
        if let ContentKind::Reasoning(body) = &content.kind {
            reasoning::add(&mut blocks, content, body)?;
            continue;
        }
        let Some(block) = block(content)? else {
            tracing::debug!(
                content = content.type_name(),
                media_type = content.media_type(),
                "this content is not sent to the service"
            );
            continue;
        };
        let mut block = block.into_map();
        marks::copy(&mut block, content);
        blocks.push(block.into());
    }
    Ok(blocks)
}

fn block(content: &Content) -> Result<Option<Item>> {
    Ok(match &content.kind {
        // The service refuses an empty text.
        ContentKind::Text(body) if body.text.is_empty() => None,
        ContentKind::Text(body) => Some(Item::new("text").with("text", body.text.as_str())),
        ContentKind::Data(_) | ContentKind::Uri(_) => image(content)?,
        ContentKind::FunctionCall(call) => Some(calls::call(content, call)?),
        ContentKind::FunctionResult(result) => calls::result(content, result)?,
        ContentKind::McpCall(call) => Some(calls::mcp_call(call)),
        ContentKind::McpResult(result) => Some(calls::mcp_result(content, result)?),
        ContentKind::Other(other) => service_block(content, other),
        _ => None,
    })
}

/// An image, from its data or from its address. Any other file gives nothing.
pub(super) fn image(content: &Content) -> Result<Option<Item>> {
    let source = match &content.kind {
        ContentKind::Data(_) | ContentKind::Uri(_)
            if !content.has_top_level_media_type("image").unwrap_or(false) =>
        {
            return Ok(None);
        }
        ContentKind::Data(_) => Item::new("base64")
            .maybe("media_type", content.media_type())
            .maybe("data", content.base64_data()?),
        ContentKind::Uri(media) => Item::new("url").with("url", media.uri.as_str()),
        _ => return Ok(None),
    };
    Ok(Some(Item::new("image").with("source", Value::from(source))))
}

/// A block of the service that the framework has no type for. It goes back as it came.
fn service_block(content: &Content, other: &OtherContent) -> Option<Item> {
    let block = get_property(&content.additional_properties, NAMESPACE, BLOCK)?;
    let is_same = kind(block) == other.type_name;
    let fields = block.as_object().filter(|_| is_same)?;
    let item = Item::new(&other.type_name);
    let fields = fields.iter().filter(|(key, _)| *key != "type");
    Some(fields.fold(item, |item, (key, value)| item.with(key, value.clone())))
}
