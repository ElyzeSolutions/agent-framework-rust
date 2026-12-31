//! Contents that are parts of a message: text, images, sound and files.

use agent_framework_core::types::{
    Content, ContentKind, HostedFile, JsonMap, MediaContent, Result, Role,
};
use serde_json::Value;

use super::annotations;
use super::item::{Item, fact, not_empty, text};

/// Other names of MP3. Names that only start in the same way, as `audio/mpegurl`, are something else.
const MP3: [&str; 5] = [
    "audio/mp3",
    "audio/mpeg",
    "audio/x-mpeg",
    "audio/mpeg3",
    "audio/x-mpeg-3",
];

/// The parts that can have a mark for the cache.
const INPUTS: [&str; 3] = ["input_text", "input_image", "input_file"];

/// True for JSON that is a part in the form of the service already.
pub(super) fn is_input(part: &Value) -> bool {
    let kind = part.get("type").and_then(Value::as_str);
    kind.is_some_and(|kind| INPUTS.contains(&kind))
}

/// One part of a message, or nothing when the service has no form for it.
pub(super) fn part(role: &Role, content: &Content) -> Result<Option<Value>> {
    let is_assistant = *role == Role::ASSISTANT;
    let item = match &content.kind {
        ContentKind::Text(body) if is_assistant => Some(output_text(content, &body.text)),
        ContentKind::Text(body) => {
            let item = Item::new("input_text").with("text", body.text.as_str());
            Some(with_breakpoint(item, content))
        }
        ContentKind::Data(media) | ContentKind::Uri(media) => file(content, media)?,
        // A file of an assistant message is a source that a hosted tool named. It is not an input.
        ContentKind::HostedFile(file) if !is_assistant => Some(hosted_file(content, file)?),
        _ => None,
    };
    if item.is_none() {
        tracing::debug!(
            content = content.type_name(),
            "the service has no form for this content"
        );
    }
    Ok(item.map(Value::from))
}

fn output_text(content: &Content, text: &str) -> Item {
    if content.is_refusal() {
        return Item::new("refusal").with("refusal", text);
    }
    let logprobs = fact(&content.additional_properties, "logprobs", "logprobs");
    Item::new("output_text")
        .with("text", text)
        .with(
            "annotations",
            annotations::write(content.annotations.as_deref()),
        )
        .maybe(
            "logprobs",
            logprobs.filter(|value| !value.is_null()).cloned(),
        )
}

pub(crate) const BREAKPOINT: &str = "prompt_cache_breakpoint";

/// Marks the last part of a message as the end of what the service keeps in its cache.
///
/// Only an input can have the mark. An output of the model or of a tool keeps its form, because another form would be another text for
/// the cache.
pub(super) fn end_cached_part(part: Option<&mut Value>) {
    let part = part.filter(|part| is_input(part));
    let part = part.and_then(Value::as_object_mut);
    if let Some(part) = part {
        let mark = || JsonMap::from_iter([("mode".to_owned(), "explicit".into())]).into();
        part.entry(BREAKPOINT).or_insert_with(mark);
    } else {
        tracing::debug!("this message cannot be the end of the cached part");
    }
}

/// Copies the mark that the program put on this content.
pub(crate) fn with_breakpoint(item: Item, content: &Content) -> Item {
    let properties = &content.additional_properties;
    let value = agent_framework_core::types::get_property(properties, "core", BREAKPOINT)
        .or_else(|| properties.get(BREAKPOINT));
    item.maybe(BREAKPOINT, value.filter(|value| value.is_object()).cloned())
}

fn file(content: &Content, media: &MediaContent) -> Result<Option<Item>> {
    let properties = &content.additional_properties;
    let wanted = wanted_type(content);
    let name = not_empty(media.name.as_deref()).or_else(|| text(properties, "filename"));
    if wanted.and_then(Value::as_str) == Some("input_file") {
        let is_data = media.uri.is_empty() || media.uri.starts_with("data:");
        let item = Item::new("input_file")
            .with(
                if is_data { "file_data" } else { "file_url" },
                media.uri.as_str(),
            )
            .maybe("filename", name);
        return Ok(Some(with_breakpoint(item, content)));
    }
    if is_image(content, wanted)? {
        let id = media.file_id.as_deref().map(Value::from);
        let id = id.or_else(|| properties.get("file_id").cloned());
        let item = Item::new("input_image")
            .with("image_url", media.uri.as_str())
            .with("detail", detail(content))
            .maybe("file_id", id.filter(|id| !id.is_null()));
        return Ok(Some(with_breakpoint(item, content)));
    }
    if content.has_top_level_media_type("audio")? {
        return Ok(sound(media));
    }
    if content.has_top_level_media_type("application")? {
        let item = Item::new("input_file")
            .with("file_data", media.uri.as_str())
            .maybe("filename", name);
        return Ok(Some(with_breakpoint(item, content)));
    }
    Ok(None)
}

fn sound(media: &MediaContent) -> Option<Item> {
    let format = sound_format(media)?;
    let mut sound = JsonMap::new();
    sound.insert("data".to_owned(), media.uri.as_str().into());
    sound.insert("format".to_owned(), format.into());
    Some(Item::new("input_audio").with("input_audio", sound))
}

/// The name of the service for a type of sound.
pub(crate) fn sound_format(media: &MediaContent) -> Option<&'static str> {
    let media_type = media.media_type.as_deref().unwrap_or_default();
    let name = media_type.split(';').next().unwrap_or_default().trim();
    if media_type.contains("wav") {
        Some("wav")
    } else if MP3.iter().any(|known| known.eq_ignore_ascii_case(name)) {
        Some("mp3")
    } else {
        tracing::warn!(media_type, "the service does not take this type of sound");
        None
    }
}

fn hosted_file(content: &Content, file: &HostedFile) -> Result<Item> {
    let has_type = file
        .media_type
        .as_ref()
        .is_some_and(|name| !name.is_empty());
    let wanted = wanted_type(content);
    let is_image = (has_type || wanted.is_some()) && is_image(content, wanted)?;
    Ok(if is_image {
        Item::new("input_image")
            .with("file_id", file.file_id.as_str())
            .with("detail", detail(content))
    } else {
        Item::new("input_file").with("file_id", file.file_id.as_str())
    })
}

/// The type that the program chose for a file.
fn wanted_type(content: &Content) -> Option<&Value> {
    let wanted = fact(
        &content.additional_properties,
        "content_type",
        "openai_content_type",
    );
    wanted.filter(|value| !value.is_null())
}

fn is_image(content: &Content, wanted: Option<&Value>) -> Result<bool> {
    match wanted {
        Some(wanted) => Ok(wanted.as_str() == Some("input_image")),
        None => content.has_top_level_media_type("image"),
    }
}

/// How exactly the model looks at an image.
pub(super) fn detail(content: &Content) -> Value {
    let detail = fact(&content.additional_properties, "image_detail", "detail");
    detail.cloned().unwrap_or_else(|| "auto".into())
}
