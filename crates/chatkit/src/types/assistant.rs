//! What the assistant wrote.

use agent_framework_core::types::JsonMap;
use serde::{Deserialize, Serialize};

use super::open::open_enum;

/// A message of the assistant.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct AssistantMessageItem {
    /// The parts of the message.
    pub content: Vec<AssistantMessageContent>,
}

/// A text of the assistant with its sources.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename = "output_text")]
#[non_exhaustive]
pub struct AssistantMessageContent {
    /// The sources of the text.
    #[serde(default)]
    pub annotations: Vec<Annotation>,
    /// The text, in Markdown.
    pub text: String,
}

impl AssistantMessageContent {
    /// A text without sources.
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            annotations: Vec::new(),
            text: text.into(),
        }
    }
}

/// A source at a place in a text.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename = "annotation")]
#[non_exhaustive]
pub struct Annotation {
    /// The source.
    pub source: Source,
    /// The place in the text.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub index: Option<i64>,
}

open_enum! {
    /// Where something comes from.
    Source {
        /// A page.
        Url(UrlSource) = "url",
        /// A file.
        File(FileSource) = "file",
        /// A thing of the program, for example a person or an order.
        Entity(EntitySource) = "entity",
    }
}

/// A page.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct UrlSource {
    /// The title.
    pub title: String,
    /// The address.
    pub url: String,
    /// More about it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Its time, as a text for the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<String>,
    /// The group in a list of sources.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// The name of the publisher.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attribution: Option<String>,
}

/// A file.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct FileSource {
    /// The title.
    pub title: String,
    /// The name of the file.
    pub filename: String,
    /// More about it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Its time, as a text for the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<String>,
    /// The group in a list of sources.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
}

/// A thing of the program.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct EntitySource {
    /// The id at the program.
    pub id: String,
    /// The title.
    pub title: String,
    /// More about it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// Its time, as a text for the person.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timestamp: Option<String>,
    /// The group in a list of sources.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// The name of an icon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub icon: Option<String>,
    /// The text beside the icon.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// The text inside of the message. Without it, the icon is there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub inline_label: Option<String>,
    /// The browser tells the program about a click.
    #[serde(default)]
    pub interactive: bool,
    /// Values for the program in the browser.
    #[serde(default)]
    pub data: JsonMap,
}
