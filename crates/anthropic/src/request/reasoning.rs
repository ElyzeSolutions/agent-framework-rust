//! Reasoning goes back to the service exactly as it came. The service checks its signature.

use agent_framework_core::types::{
    Content, Error, ErrorKind, ReasoningContent, Result, get_property,
};
use serde_json::Value;

use super::item::{Item, kind, not_empty};
use crate::{NAMESPACE, REASONING_BLOCK};

/// Adds a reasoning to the blocks of its message.
pub(super) fn add(
    blocks: &mut Vec<Value>,
    content: &Content,
    reasoning: &ReasoningContent,
) -> Result<()> {
    let signature = not_empty(reasoning.protected_data.as_deref());
    let native = get_property(&content.additional_properties, NAMESPACE, REASONING_BLOCK);
    if is_redacted(content) {
        let data = signature.ok_or_else(|| {
            let text = "Anthropic redacted thinking content is missing its opaque payload.";
            Error::new(ErrorKind::Content, text)
        })?;
        blocks.push(Item::new("redacted_thinking").with("data", data).into());
        return Ok(());
    }
    let Some(text) = reasoning.text.as_deref() else {
        // A signature alone belongs to the thinking before it.
        let last = blocks.last_mut().filter(|last| kind(last) == "thinking");
        if let (Some(signature), Some(Value::Object(last))) = (signature, last) {
            last.entry("signature").or_insert_with(|| signature.into());
        }
        return Ok(());
    };
    let is_native = native.and_then(Value::as_str) == Some("thinking");
    let has_id = not_empty(reasoning.id.as_deref()).is_some();
    let block = if has_id && signature.is_none() && !is_native {
        // A summary of another provider. As thinking, the service would refuse it.
        if text.is_empty() {
            return Ok(());
        }
        Item::new("text").with("text", text)
    } else {
        Item::new("thinking")
            .with("thinking", text)
            .maybe("signature", signature)
    };
    blocks.push(block.into());
    Ok(())
}

/// True for a reasoning that only the service can read.
pub(super) fn is_redacted(content: &Content) -> bool {
    let native = get_property(&content.additional_properties, NAMESPACE, REASONING_BLOCK);
    native.and_then(Value::as_str) == Some("redacted_thinking")
}
