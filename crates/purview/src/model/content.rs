//! A content that the service must look at.

use std::fmt;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde::{Deserialize, Serialize, Serializer};

use super::Activity;

/// The content itself. Its debug form shows only how long it is.
#[derive(Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "@odata.type")]
#[non_exhaustive]
pub enum PurviewContent {
    /// A text.
    #[serde(rename = "microsoft.graph.textContent")]
    Text {
        /// The text.
        data: String,
    },
    /// Bytes, for example of a picture.
    #[serde(rename = "microsoft.graph.binaryContent")]
    Binary {
        /// The bytes. In JSON they are base64.
        #[serde(serialize_with = "as_base64")]
        data: Vec<u8>,
    },
}

fn as_base64<S: Serializer>(data: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.serialize_str(&STANDARD.encode(data))
}

impl PurviewContent {
    /// A text.
    pub fn text(data: impl Into<String>) -> Self {
        Self::Text { data: data.into() }
    }

    /// Bytes.
    pub fn binary(data: impl Into<Vec<u8>>) -> Self {
        Self::Binary { data: data.into() }
    }
}

impl fmt::Debug for PurviewContent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let (name, bytes) = match self {
            Self::Text { data } => ("Text", data.len()),
            Self::Binary { data } => ("Binary", data.len()),
        };
        f.debug_struct(name).field("bytes", &bytes).finish()
    }
}

/// One part of a message or a file, with what the service must know about it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ContentEntry {
    /// Whether it is a part of a conversation or a file.
    #[serde(flatten)]
    pub kind: ContentEntryKind,
    /// The id of this part.
    pub identifier: String,
    /// The content.
    pub content: PurviewContent,
    /// A name for a person.
    pub name: String,
    /// The same id for all parts of one conversation.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub correlation_id: Option<String>,
    /// The place in the conversation. It only grows.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub sequence_number: Option<i64>,
    /// How long the complete content is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub length: Option<i64>,
    /// True when a part of the content is missing.
    pub is_truncated: bool,
    /// When it was made, in the form of RFC 3339.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub created_date_time: Option<String>,
    /// When it was changed, in the form of RFC 3339.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub modified_date_time: Option<String>,
}

impl ContentEntry {
    /// A part of a conversation.
    pub fn conversation(
        identifier: impl Into<String>,
        content: PurviewContent,
        name: impl Into<String>,
    ) -> Self {
        Self {
            kind: ContentEntryKind::Conversation(ConversationDetails::default()),
            identifier: identifier.into(),
            content,
            name: name.into(),
            correlation_id: None,
            sequence_number: None,
            length: None,
            is_truncated: false,
            created_date_time: None,
            modified_date_time: None,
        }
    }

    /// A file.
    pub fn file(
        identifier: impl Into<String>,
        content: PurviewContent,
        name: impl Into<String>,
        owner_id: Option<String>,
    ) -> Self {
        Self {
            kind: ContentEntryKind::File { owner_id },
            ..Self::conversation(identifier, content, name)
        }
    }
}

/// What a content belongs to.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(tag = "@odata.type")]
#[non_exhaustive]
pub enum ContentEntryKind {
    /// A conversation.
    #[serde(rename = "microsoft.graph.processConversationMetadata")]
    Conversation(ConversationDetails),
    /// A file.
    #[serde(
        rename = "microsoft.graph.processFileMetadata",
        rename_all = "camelCase"
    )]
    File {
        /// The id of the owner.
        #[serde(skip_serializing_if = "Option::is_none")]
        owner_id: Option<String>,
    },
}

/// More about a part of a conversation.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationDetails {
    /// The message that this one answers.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub parent_message_id: Option<String>,
    /// What was read for the answer.
    #[serde(rename = "accessedResources_v2", skip_serializing_if = "Vec::is_empty")]
    pub accessed_resources: Vec<AccessedResource>,
    /// The plugins that took part.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub plugins: Vec<Participant>,
    /// The agents that took part.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub agents: Vec<Participant>,
}

/// A file or a page that was read for an answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AccessedResource {
    /// The id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identifier: Option<String>,
    /// The name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The address.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// The id of its sensitivity label.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label_id: Option<String>,
    /// What was done with it, for example `read`.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub access_type: Option<String>,
    /// Whether it worked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
    /// True when it tried to give orders to the model.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub is_cross_prompt_injection_detected: Option<bool>,
}

/// A plugin or an agent.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Participant {
    /// The id.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub identifier: Option<String>,
    /// The name.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// The version.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub version: Option<String>,
}

/// A content with the program that has it.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ContentToProcess {
    /// The parts.
    pub content_entries: Vec<ContentEntry>,
    /// What happens with the content.
    pub activity_metadata: ActivityMetadata,
    /// The device of the person.
    pub device_metadata: DeviceMetadata,
    /// The program that asks.
    pub integrated_app_metadata: AppMetadata,
    /// The program that has the content.
    pub protected_app_metadata: ProtectedAppMetadata,
}

impl ContentToProcess {
    /// A content with the program that has it.
    #[must_use]
    pub fn new(
        content_entries: Vec<ContentEntry>,
        activity_metadata: ActivityMetadata,
        device_metadata: DeviceMetadata,
        integrated_app_metadata: AppMetadata,
        protected_app_metadata: ProtectedAppMetadata,
    ) -> Self {
        Self {
            content_entries,
            activity_metadata,
            device_metadata,
            integrated_app_metadata,
            protected_app_metadata,
        }
    }
}

/// What happens with a content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[non_exhaustive]
pub struct ActivityMetadata {
    /// The activity.
    pub activity: Activity,
}

impl ActivityMetadata {
    /// What happens with a content.
    #[must_use]
    pub fn new(activity: Activity) -> Self {
        Self { activity }
    }
}

/// The device of a person.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceMetadata {
    /// The address in the network.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ip_address: Option<String>,
    /// The operating system.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub operating_system_specifications: Option<OperatingSystem>,
}

/// An operating system.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct OperatingSystem {
    /// The name.
    #[serde(rename = "operatingSystemPlatform")]
    pub platform: String,
    /// The version.
    #[serde(rename = "operatingSystemVersion")]
    pub version: String,
}

/// The name and the version of a program.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct AppMetadata {
    /// The name.
    pub name: String,
    /// The version.
    pub version: String,
}

/// The program that has a content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
#[non_exhaustive]
pub struct ProtectedAppMetadata {
    /// The name.
    pub name: String,
    /// The version.
    pub version: String,
    /// Where the program is.
    pub application_location: PolicyLocation,
}

impl ProtectedAppMetadata {
    /// The program that has a content.
    #[must_use]
    pub fn new(
        name: impl Into<String>,
        version: impl Into<String>,
        application_location: PolicyLocation,
    ) -> Self {
        Self {
            name: name.into(),
            version: version.into(),
            application_location,
        }
    }
}

/// A place that a policy knows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[non_exhaustive]
pub struct PolicyLocation {
    /// What kind of place it is, for example [`APPLICATION`](Self::APPLICATION).
    #[serde(
        rename = "@odata.type",
        default,
        deserialize_with = "super::or_default"
    )]
    pub data_type: String,
    /// The place.
    #[serde(default, deserialize_with = "super::or_default")]
    pub value: String,
}

impl PolicyLocation {
    /// The id of an application.
    pub const APPLICATION: &'static str = "microsoft.graph.policyLocationApplication";
    /// An address.
    pub const URL: &'static str = "microsoft.graph.policyLocationUrl";
    /// The name of a domain.
    pub const DOMAIN: &'static str = "microsoft.graph.policyLocationDomain";

    /// A place.
    pub fn new(data_type: impl Into<String>, value: impl Into<String>) -> Self {
        Self {
            data_type: data_type.into(),
            value: value.into(),
        }
    }
}
