//! What a person wrote, and the files with it.

use std::collections::BTreeMap;

use agent_framework_core::types::JsonMap;
use serde::{Deserialize, Serialize};

use super::open::open_enum;

/// A message of a person.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct UserMessageItem {
    /// The parts of the message.
    pub content: Vec<UserMessageContent>,
    /// The files.
    #[serde(default)]
    pub attachments: Vec<Attachment>,
    /// The part of the conversation that the person marked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub quoted_text: Option<String>,
    /// What the person chose for this message.
    pub inference_options: InferenceOptions,
}

open_enum! {
    /// A part of a message of a person.
    UserMessageContent {
        /// A text.
        Text(UserMessageText) = "input_text",
        /// A thing that the person named with `@`.
        Tag(UserMessageTag) = "input_tag",
    }
}

/// A text.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct UserMessageText {
    /// The text.
    pub text: String,
}

impl UserMessageContent {
    /// A text.
    pub fn text(text: impl Into<String>) -> Self {
        Self::Text(UserMessageText { text: text.into() })
    }
}

/// A thing of the program that the person named with `@`.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct UserMessageTag {
    /// The id at the program. The browser sent it: check that the person may see the thing.
    pub id: String,
    /// The text in the message.
    pub text: String,
    /// Values from the browser.
    pub data: JsonMap,
    /// The group in the list of tags.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub group: Option<String>,
    /// The browser tells the program about a click.
    #[serde(default)]
    pub interactive: bool,
}

/// What a person chose for a message.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct InferenceOptions {
    /// The tool that the assistant shall use.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_choice: Option<ToolChoice>,
    /// The model. The browser sent it: check that the person may use it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<String>,
}

/// A tool that a person chose.
#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct ToolChoice {
    /// The id of the tool.
    pub id: String,
}

open_enum! {
    /// A file of a message. Its bytes are at the program.
    Attachment {
        /// A file.
        File(FileAttachment) = "file",
        /// An image.
        Image(ImageAttachment) = "image",
    }
}

impl Attachment {
    /// The id, unless the type is unknown.
    #[must_use]
    pub fn id(&self) -> Option<&str> {
        match self {
            Self::File(file) => Some(&file.id),
            Self::Image(image) => Some(&image.id),
            Self::Unknown(_) => None,
        }
    }

    /// The type of the file. The browser sent it.
    #[must_use]
    pub fn mime_type(&self) -> Option<&str> {
        match self {
            Self::File(file) => Some(&file.mime_type),
            Self::Image(image) => Some(&image.mime_type),
            Self::Unknown(_) => None,
        }
    }

    /// The thread that the file belongs to. It is there after the message was saved.
    #[must_use]
    pub fn thread_id(&self) -> Option<&str> {
        match self {
            Self::File(file) => file.thread_id.as_deref(),
            Self::Image(image) => image.thread_id.as_deref(),
            Self::Unknown(fields) => fields.get("thread_id")?.as_str(),
        }
    }

    /// Removes the values that are only for the program.
    pub(super) fn hide(&mut self) {
        match self {
            Self::File(file) => file.metadata = None,
            Self::Image(image) => image.metadata = None,
            Self::Unknown(fields) => {
                fields.remove("metadata");
            }
        }
    }
}

/// A file that is no image.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct FileAttachment {
    /// The id at the program.
    pub id: String,
    /// The name of the file.
    pub name: String,
    /// The type of the file.
    pub mime_type: String,
    /// Where the browser sends the bytes. None after that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upload_descriptor: Option<UploadDescriptor>,
    /// The thread that the file belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    /// Values of the program. The browser must not get them: see
    /// [`ThreadStreamEvent::for_browser`](super::ThreadStreamEvent::for_browser).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<JsonMap>,
}

/// An image.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct ImageAttachment {
    /// The id at the program.
    pub id: String,
    /// The name of the file.
    pub name: String,
    /// The type of the file.
    pub mime_type: String,
    /// The address of a small form of the image.
    pub preview_url: String,
    /// Where the browser sends the bytes. None after that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub upload_descriptor: Option<UploadDescriptor>,
    /// The thread that the file belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thread_id: Option<String>,
    /// Values of the program. The browser must not get them: see
    /// [`ThreadStreamEvent::for_browser`](super::ThreadStreamEvent::for_browser).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata: Option<JsonMap>,
}

/// Where the browser sends the bytes of a file.
#[derive(Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct UploadDescriptor {
    /// The address. It can have a signature.
    pub url: String,
    /// `POST` or `PUT`.
    pub method: String,
    /// Headers of the request.
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
}

/// The address and the headers can have a secret.
impl std::fmt::Debug for UploadDescriptor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("UploadDescriptor")
            .field("method", &self.method)
            .finish_non_exhaustive()
    }
}
