//! The parts of a message.

use a2a::{Part, PartContent, Role as WireRole};
use agent_framework_core::types::{
    Content, ContentKind, Error, ErrorKind, JsonMap, MediaContent, MergeMode, Raw, Result, Role,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;

use super::metadata::to_wire;
use super::{base64_of, joined};

/// The type of bytes that nobody described.
const BYTES: &str = "application/octet-stream";

/// The role of a message of another agent.
#[must_use]
pub fn role_of(role: &WireRole) -> Role {
    if *role == WireRole::Agent {
        Role::ASSISTANT
    } else {
        Role::USER
    }
}

/// Reads the parts of a message.
///
/// A `data` part becomes its JSON text. With [`MergeMode::Replace`] the parts are one snapshot: the first text replaces the text
/// before it, and each later text of the same list goes behind it.
///
/// # Errors
///
/// The address of a file is empty, has no scheme, or is a `data:` address with a mistake.
pub fn contents_from_parts(parts: &[Part], merge_mode: Option<MergeMode>) -> Result<Vec<Content>> {
    let mut text_mode = merge_mode;
    let mut read = |part: &Part| {
        let mut content = match &part.content {
            PartContent::Text(text) => joining(Content::text(text), &mut text_mode),
            PartContent::Data(value) => {
                joining(Content::text(format!("{value:#}")), &mut text_mode)
            }
            PartContent::Url(url) => file_at(url, part.media_type.as_deref())?,
            PartContent::Raw(bytes) => {
                let named = part.media_type.as_deref().filter(|name| !name.is_empty());
                Content::data(bytes, named.unwrap_or(BYTES))
            }
        };
        if let Some(media) = content.as_media_mut() {
            media.name.clone_from(&part.filename);
        }
        content.additional_properties = joined([&part.metadata]);
        content.raw = Raw::new(part.clone());
        Ok(content)
    };
    parts.iter().map(&mut read).collect()
}

fn joining(content: Content, mode: &mut Option<MergeMode>) -> Content {
    let Some(now) = *mode else {
        return content;
    };
    *mode = Some(MergeMode::Append);
    content.with_merge_mode(now)
}

fn file_at(url: &str, media_type: Option<&str>) -> Result<Content> {
    let media_type = media_type.filter(|name| !name.is_empty());
    // The empty name says that the other agent gave no type. An address with the data inside names its type itself.
    let media_type = media_type.or((!url.starts_with("data:")).then_some(""));
    Content::uri(url, media_type).map_err(|error| {
        let message = format!("The agent sent a file with a wrong address: {error}");
        Error::new(ErrorKind::AgentInvalidResponse, message).with_source(error)
    })
}

/// Writes contents as parts for another agent.
///
/// # Errors
///
/// A content has a type that the protocol does not have, or its data is not valid base64.
pub fn parts_from_contents<'a>(
    contents: impl IntoIterator<Item = &'a Content>,
) -> Result<Vec<Part>> {
    contents.into_iter().map(part_from_content).collect()
}

fn part_from_content(content: &Content) -> Result<Part> {
    let properties = &content.additional_properties;
    match &content.kind {
        ContentKind::Text(body) => Ok(part(PartContent::Text(body.text.clone()), properties)),
        ContentKind::Error(body) => {
            let text = body.message.as_deref().filter(|text| !text.is_empty());
            let text = text.unwrap_or("An error occurred.").to_owned();
            Ok(part(PartContent::Text(text), properties))
        }
        ContentKind::Uri(media) => {
            let url = PartContent::Url(media.uri.clone());
            Ok(file(part(url, properties), media))
        }
        ContentKind::Data(media) => {
            let bytes = STANDARD.decode(base64_of(&media.uri)?).map_err(|error| {
                refuse(format!("A file has no valid base64 data: {error}")).with_source(error)
            })?;
            Ok(file(part(PartContent::Raw(bytes), properties), media))
        }
        ContentKind::HostedFile(body) => {
            let mut part = part(PartContent::Url(body.file_id.clone()), properties);
            part.media_type = given(body.media_type.as_deref());
            part.filename = given(body.name.as_deref());
            Ok(part)
        }
        other => Err(refuse(format!(
            "Unknown content type: {}",
            other.type_name()
        ))),
    }
}

fn part(content: PartContent, properties: &JsonMap) -> Part {
    Part {
        content,
        filename: None,
        media_type: None,
        metadata: to_wire(properties),
    }
}

fn file(mut part: Part, media: &MediaContent) -> Part {
    part.media_type = given(media.media_type.as_deref());
    part.filename = given(media.name.as_deref());
    part
}

fn given(text: Option<&str>) -> Option<String> {
    text.filter(|text| !text.is_empty()).map(str::to_owned)
}

fn refuse(message: String) -> Error {
    Error::new(ErrorKind::AgentInvalidRequest, message)
}
