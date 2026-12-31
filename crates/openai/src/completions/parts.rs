//! Contents that are parts of a message: text, images, sound and files.

use agent_framework_core::types::{Content, ContentKind, JsonMap, MediaContent, Result, Role};
use serde_json::Value;

use crate::request::item::{Item, fact, not_empty, text};
use crate::request::parts::{sound_format, with_breakpoint};

/// One part of a message, or nothing when the service has no form for it.
pub(super) fn part(role: &Role, content: &Content) -> Result<Option<Value>> {
    let item = match &content.kind {
        ContentKind::Text(body) => Some(Item::new("text").with("text", body.text.as_str())),
        ContentKind::Data(media) | ContentKind::Uri(media) => file(content, media)?,
        // A file of an assistant message is a source that a hosted tool named. It is not an input.
        ContentKind::HostedFile(file) if *role != Role::ASSISTANT => {
            Some(inner("file", [("file_id", Some(file.file_id.as_str()))]))
        }
        _ => None,
    };
    if item.is_none() {
        let content = content.type_name();
        // Safe in a log: `content` is the name of a type.
        tracing::debug!(content, "the service has no form for this content");
    }
    Ok(item.map(|item| with_breakpoint(item, content).into()))
}

/// A part with one object inside. The name of its field is the type.
fn inner<const N: usize>(kind: &str, fields: [(&str, Option<&str>); N]) -> Item {
    let fields = fields.into_iter();
    let fields = fields.filter_map(|(key, value)| Some((key.to_owned(), value?.into())));
    Item::new(kind).with(kind, JsonMap::from_iter(fields))
}

fn file(content: &Content, media: &MediaContent) -> Result<Option<Item>> {
    let properties = &content.additional_properties;
    let uri = media.uri.as_str();
    if content.has_top_level_media_type("image")? {
        let detail = fact(properties, "image_detail", "detail").and_then(Value::as_str);
        let fields = [("url", Some(uri)), ("detail", detail)];
        return Ok(Some(inner("image_url", fields)));
    }
    if content.has_top_level_media_type("audio")? {
        // The service wants the data alone, without the start of the address.
        let is_data = uri.starts_with("data:");
        let data = uri.split_once(',').filter(|_| is_data);
        let data = data.map_or(uri, |(_, data)| data);
        let format = sound_format(media);
        return Ok(format.map(|format| {
            let fields = [("data", Some(data)), ("format", Some(format))];
            inner("input_audio", fields)
        }));
    }
    if content.has_top_level_media_type("application")? && uri.starts_with("data:") {
        let name = not_empty(media.name.as_deref()).or_else(|| text(properties, "filename"));
        return Ok(Some(inner(
            "file",
            [("file_data", Some(uri)), ("filename", name)],
        )));
    }
    let media_type = media.media_type.as_deref();
    tracing::warn!(
        media_type,
        "the service does not take this file, so it is not sent"
    );
    Ok(None)
}
