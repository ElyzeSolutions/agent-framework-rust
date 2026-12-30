//! A message.

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::content::read_contents;
use crate::type_name::check_type;
use crate::{Content, Error, JsonMap, Phase, Raw, Result, Role};

/// The key of the phase in the open properties. Python refuses a message with a field that it does not know, but it keeps these.
const PHASE: &str = "_phase";

/// A message: who wrote it, and its parts.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename = "message", try_from = "MessageJson")]
pub struct Message {
    /// Who wrote it.
    pub role: Role,
    /// The parts.
    pub contents: Vec<Content>,
    /// The name of the author, when there are several.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub author_name: Option<String>,
    /// The id of the message. The framework does not invent it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message_id: Option<String>,
    /// JSON that the framework carries and does not read, except its own keys.
    pub additional_properties: JsonMap,
    /// What the provider gave. It is not in JSON.
    #[serde(skip)]
    pub raw: Raw,
}

/// A message as it is in JSON.
#[derive(Deserialize)]
struct MessageJson {
    #[serde(rename = "type")]
    type_name: Option<String>,
    role: Role,
    #[serde(default, deserialize_with = "read_contents")]
    contents: Vec<Content>,
    author_name: Option<String>,
    message_id: Option<String>,
    additional_properties: Option<JsonMap>,
}

impl TryFrom<MessageJson> for Message {
    type Error = Error;

    fn try_from(json: MessageJson) -> Result<Self> {
        check_type("message", json.type_name.as_deref())?;
        Ok(Self {
            role: json.role,
            contents: json.contents,
            author_name: json.author_name,
            message_id: json.message_id,
            additional_properties: json.additional_properties.unwrap_or_default(),
            raw: Raw::default(),
        })
    }
}

impl Message {
    /// A message with these parts.
    #[must_use]
    pub fn new(role: Role, contents: Vec<Content>) -> Self {
        Self {
            role,
            contents,
            author_name: None,
            message_id: None,
            additional_properties: JsonMap::new(),
            raw: Raw::default(),
        }
    }

    /// Instructions for the model.
    pub fn system(text: impl Into<String>) -> Self {
        Self::new(Role::SYSTEM, vec![Content::text(text)])
    }

    /// A text of a person.
    pub fn user(text: impl Into<String>) -> Self {
        Self::new(Role::USER, vec![Content::text(text)])
    }

    /// A text of the model.
    pub fn assistant(text: impl Into<String>) -> Self {
        Self::new(Role::ASSISTANT, vec![Content::text(text)])
    }

    /// Results of tools.
    #[must_use]
    pub fn tool(contents: Vec<Content>) -> Self {
        Self::new(Role::TOOL, contents)
    }

    /// Sets the id.
    #[must_use]
    pub fn with_id(mut self, id: impl Into<String>) -> Self {
        self.message_id = Some(id.into());
        self
    }

    /// Sets the name of the author.
    #[must_use]
    pub fn with_author(mut self, name: impl Into<String>) -> Self {
        self.author_name = Some(name.into());
        self
    }

    /// Adds an open property.
    #[must_use]
    pub fn with_property(mut self, key: impl Into<String>, value: impl Into<Value>) -> Self {
        self.additional_properties.insert(key.into(), value.into());
        self
    }

    /// What the text of this message is for, when the model said it.
    #[must_use]
    pub fn phase(&self) -> Option<Phase> {
        let name = self.additional_properties.get(PHASE)?.as_str()?;
        Some(name.to_owned().into())
    }

    /// Says what the text of this message is for. It is an open property, so a stored message keeps it.
    pub fn set_phase(&mut self, phase: &Phase) {
        let name = Value::from(phase.as_str());
        self.additional_properties.insert(PHASE.to_owned(), name);
    }

    /// The texts of all `text` parts, with one space between them.
    #[must_use]
    pub fn text(&self) -> String {
        let texts: Vec<_> = self.contents.iter().filter_map(Content::as_text).collect();
        texts.join(" ")
    }
}

impl From<&str> for Message {
    fn from(text: &str) -> Self {
        Self::user(text)
    }
}

impl From<String> for Message {
    fn from(text: String) -> Self {
        Self::user(text)
    }
}

impl From<Content> for Message {
    fn from(content: Content) -> Self {
        Self::new(Role::USER, vec![content])
    }
}
