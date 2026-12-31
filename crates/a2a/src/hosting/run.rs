//! From a message to a run, and from an answer to parts.

use a2a::{Message as WireMessage, Part, PartContent};
use agent_framework_core::RunRequest;
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, ContentKind, MediaContent, Message, Result, Role,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::{Serialize, Serializer};
use serde_json::Value;

use super::modes::{JSON, Modes, TEXT};
use super::{A2AValue, invalid};
use crate::convert::{contents_from_parts, message_properties, to_wire};

/// Makes a run of a message.
///
/// A `data` part becomes its JSON text. The metadata of the message is in its properties, under `a2a`. The request has no session, and
/// it asks for a stream as each new request does: change its fields as you need them.
///
/// With modes, each part must be of a type that the card names.
///
/// ```
/// use agent_framework_a2a::protocol::{Message, Part, Role};
/// use agent_framework_a2a::{Modes, a2a_to_run};
///
/// let message = Message::new(Role::User, vec![Part::text("Hello")]);
/// let request = a2a_to_run(&message, Some(&Modes::new(["text"])?))?;
/// assert_eq!(request.input[0].text(), "Hello");
/// # Ok::<(), agent_framework_core::types::Error>(())
/// ```
///
/// # Errors
///
/// The message has no parts, a part is not of one of the types, or a file has a wrong address.
pub fn a2a_to_run(message: &WireMessage, input_modes: Option<&Modes>) -> Result<RunRequest> {
    if let Some(modes) = input_modes {
        modes.check_input(&message.parts)?;
    }
    if message.parts.is_empty() {
        let text =
            "A2A message has no supported text, URL, raw, or data parts to convert to a run.";
        return Err(invalid(text));
    }
    let contents = message.parts.iter().map(content_of);
    let mut read = Message::new(Role::USER, contents.collect::<Result<Vec<_>>>()?);
    read.message_id = Some(message.message_id.clone()).filter(|id| !id.is_empty());
    read.additional_properties = message_properties(&message.metadata);
    Ok(RunRequest::new(read))
}

fn content_of(part: &Part) -> Result<Content> {
    let read = contents_from_parts(std::slice::from_ref(part), None)?;
    let mut read = read.into_iter().next().unwrap_or_else(|| Content::text(""));
    if let (PartContent::Data(value), ContentKind::Text(body)) = (&part.content, &mut read.kind) {
        body.text = compact(value)?;
    }
    Ok(read)
}

/// JSON on one line with its keys in order, so the same value always gives the same text.
pub(super) fn compact(value: &Value) -> Result<String> {
    Ok(serde_json::to_string(&Sorted(value))?)
}

struct Sorted<'a>(&'a Value);

impl Serialize for Sorted<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> std::result::Result<S::Ok, S::Error> {
        match self.0 {
            Value::Array(items) => serializer.collect_seq(items.iter().map(Sorted)),
            Value::Object(fields) => {
                let mut fields: Vec<_> = fields.iter().collect();
                fields.sort_unstable_by_key(|(name, _)| *name);
                let fields = fields.into_iter();
                serializer.collect_map(fields.map(|(name, value)| (name, Sorted(value))))
            }
            other => other.serialize(serializer),
        }
    }
}

/// What an agent gave: a whole answer, one message, or a part of a stream.
#[derive(Debug, Clone, Copy)]
#[non_exhaustive]
pub enum RunOutput<'a> {
    /// A whole answer. Its messages follow each other.
    Response(&'a AgentResponse),
    /// One message.
    Message(&'a Message),
    /// A part of a stream.
    Update(&'a AgentResponseUpdate),
}

impl<'a> From<&'a AgentResponse> for RunOutput<'a> {
    fn from(response: &'a AgentResponse) -> Self {
        Self::Response(response)
    }
}

impl<'a> From<&'a Message> for RunOutput<'a> {
    fn from(message: &'a Message) -> Self {
        Self::Message(message)
    }
}

impl<'a> From<&'a AgentResponseUpdate> for RunOutput<'a> {
    fn from(update: &'a AgentResponseUpdate) -> Self {
        Self::Update(update)
    }
}

/// Makes parts of what an agent gave. The program puts them into messages or artifacts.
///
/// Texts and files go out, with the properties of each content as metadata. Messages of a person, tool calls and the like stay inside.
///
/// With modes, each part must be of a type that the card names. When it names `application/json` and not `text`, a text must be JSON,
/// and becomes a `data` part.
///
/// # Errors
///
/// A part is not of one of the types, or a file has no valid base64 data.
pub fn a2a_from_run<'a>(
    output: impl Into<RunOutput<'a>>,
    output_modes: Option<&Modes>,
) -> Result<Vec<Part>> {
    let mut parts = Vec::new();
    match output.into() {
        RunOutput::Response(response) => {
            for message in &response.messages {
                read(&message.role, &message.contents, output_modes, &mut parts)?;
            }
        }
        RunOutput::Message(message) => {
            read(&message.role, &message.contents, output_modes, &mut parts)?;
        }
        RunOutput::Update(update) => {
            let role = update.role.as_ref().unwrap_or(&Role::ASSISTANT);
            read(role, &update.contents, output_modes, &mut parts)?;
        }
    }
    if let Some(modes) = output_modes {
        modes.check_output(&parts)?;
    }
    Ok(parts)
}

fn read(
    role: &Role,
    contents: &[Content],
    modes: Option<&Modes>,
    parts: &mut Vec<Part>,
) -> Result<()> {
    if *role == Role::USER {
        return Ok(());
    }
    for content in contents {
        let mut part = match &content.kind {
            ContentKind::Text(body) => part_from_text(&body.text, modes)?,
            ContentKind::Uri(media) => file(PartContent::Url(media.uri.clone()), media),
            ContentKind::Data(media) => file(PartContent::Raw(bytes_of(&media.uri)?), media),
            _ => {
                let kind = content.type_name();
                tracing::warn!(
                    "Agent Framework content type {kind} is not supported by A2A and was omitted."
                );
                continue;
            }
        };
        part.metadata = to_wire(&content.additional_properties);
        parts.push(part);
    }
    Ok(())
}

/// A text as a part of a type that the card names.
pub(super) fn part_from_text(text: &str, modes: Option<&Modes>) -> Result<Part> {
    let Some(modes) = modes.filter(|modes| !modes.allows(TEXT)) else {
        return Ok(Part::text(text));
    };
    if modes.allows(JSON) {
        let value = serde_json::from_str(text).map_err(|error| {
            let text =
                "Agent Framework text output is not valid JSON for A2A application/json mode.";
            invalid(text).with_source(error)
        })?;
        return Ok(Part::data(value));
    }
    Err(invalid(format!(
        "Agent Framework text output cannot be converted to the advertised A2A modes: {}.",
        modes.listed()
    )))
}

fn file(content: PartContent, media: &MediaContent) -> Part {
    let given = |text: &Option<String>| text.clone().filter(|text| !text.is_empty());
    Part {
        content,
        filename: given(&media.name),
        media_type: given(&media.media_type),
        metadata: None,
    }
}

fn bytes_of(uri: &str) -> Result<Vec<u8>> {
    let split = uri.split_once(',');
    let split = split.filter(|(head, _)| head.starts_with("data:") && head.contains(";base64"));
    let Some((_, encoded)) = split else {
        return Err(invalid(
            "Agent Framework data content must contain a base64 data URI.",
        ));
    };
    STANDARD.decode(encoded).map_err(|error| {
        let text = "Agent Framework data content contains invalid base64 data.";
        invalid(text).with_source(error)
    })
}

impl A2AValue {
    /// Makes one part of the value.
    ///
    /// A text and JSON go over into each other when the card names only the other type.
    ///
    /// # Errors
    ///
    /// The value has no form of one of the types.
    pub fn to_part(&self, output_modes: Option<&Modes>) -> Result<Part> {
        let part = match self {
            Self::Text(text) => part_from_text(text, output_modes)?,
            Self::Bytes(bytes) => Part::raw(bytes.clone()).with_media_type(super::modes::BYTES),
            Self::Json(value) => match output_modes {
                Some(modes) if modes.allows(TEXT) && !modes.allows(JSON) => {
                    Part::text(compact(value)?)
                }
                _ => Part::data(value.clone()),
            },
        };
        if let Some(modes) = output_modes {
            modes.check_output(std::slice::from_ref(&part))?;
        }
        Ok(part)
    }
}
