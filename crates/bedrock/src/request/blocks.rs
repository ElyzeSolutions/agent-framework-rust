//! Texts, images and reasoning become blocks of the service.

use agent_framework_core::types::{
    Content, ContentKind, ReasoningContent, Result, Role, get_property,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::{Value, json};

use crate::{NAMESPACE, OLD_REDACTED, REDACTED, object};

/// `None`: the service has no place for this content.
pub(super) fn write(content: &Content, role: &Role) -> Result<Option<Value>> {
    Ok(match &content.kind {
        // The service refuses a request with an empty text.
        ContentKind::Text(body) if body.text.trim().is_empty() => None,
        ContentKind::Text(body) => Some(json!({"text": body.text})),
        ContentKind::Data(_) if *role == Role::USER => image(content)?,
        ContentKind::Uri(media) if *role == Role::USER => {
            let media_type = media.media_type.as_deref();
            tracing::warn!(
                media_type,
                "Skipping a file with an address: Bedrock accepts only the data of an image."
            );
            None
        }
        ContentKind::Reasoning(body) if *role == Role::ASSISTANT => reasoning(content, body),
        _ => None,
    })
}

fn image(content: &Content) -> Result<Option<Value>> {
    let media_type = content.media_type().unwrap_or_default();
    let is_image = content.media_type().is_some() && content.has_top_level_media_type("image")?;
    let format = media_type.split_once('/').map_or("", |(_, format)| format);
    // A parameter is not a part of the name: `image/png; name=a`.
    let format = format.split(';').next().unwrap_or_default().trim();
    let format = format.to_ascii_lowercase();
    let format = if format == "jpg" { "jpeg" } else { &format };
    if !is_image || !matches!(format, "gif" | "jpeg" | "png" | "webp") {
        tracing::warn!(
            "Skipping {media_type} data: Bedrock accepts gif, jpeg, png or webp images."
        );
        return Ok(None);
    }
    let Some(bytes) = content.bytes()? else {
        return Ok(None);
    };
    let source = object([("bytes", STANDARD.encode(bytes).into())]);
    let image = object([("format", format.into()), ("source", source)]);
    Ok(Some(object([("image", image)])))
}

/// A model that thinks and calls a tool wants its reasoning back exactly as it was.
fn reasoning(content: &Content, body: &ReasoningContent) -> Option<Value> {
    let properties = &content.additional_properties;
    let mark = get_property(properties, NAMESPACE, REDACTED);
    let mark = mark.or_else(|| properties.get(OLD_REDACTED));
    let sealed = body.protected_data.as_deref();
    let sealed = sealed.filter(|data| !data.is_empty());
    if mark.and_then(Value::as_bool) == Some(true) {
        let data = sealed?;
        if STANDARD.decode(data).is_err() {
            tracing::warn!(
                "Skipping redacted reasoning for Bedrock: protected_data is not valid base64"
            );
            return None;
        }
        return Some(json!({"reasoningContent": {"redactedContent": data}}));
    }
    let mut text = json!({"text": body.text.as_deref()?});
    if let (Some(signature), Value::Object(text)) = (sealed, &mut text) {
        text.insert("signature".to_owned(), signature.into());
    }
    Some(json!({"reasoningContent": {"reasoningText": text}}))
}
