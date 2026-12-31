use std::fmt;

use serde::Serialize;

use crate::ShownUri;

/// Text of a message.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct TextContent {
    /// The text.
    pub text: String,
}

/// What the model thought before it answered.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ReasoningContent {
    /// The id of the provider for this item.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The text. No text and an empty text are different values.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub text: Option<String>,
    /// Data that only the provider can read, for example a signature. It must go back unchanged.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub protected_data: Option<String>,
    /// The state of the item at the provider.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub status: Option<String>,
}

/// A failure that is a part of the conversation.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct ErrorContent {
    /// The message.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub message: Option<String>,
    /// A short code.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_code: Option<String>,
    /// More data for a person.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error_details: Option<String>,
}

/// A person must give a consent on a page before the work can go on.
#[derive(Clone, Default, PartialEq, Eq, Serialize)]
pub struct ConsentRequest {
    /// The id that the service gave to the request.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub id: Option<String>,
    /// The address of the page.
    pub consent_link: String,
}

/// The query of the address belongs to one sign-in.
impl fmt::Debug for ConsentRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let Self { id, consent_link } = self;
        f.debug_struct("ConsentRequest")
            .field("id", id)
            .field("consent_link", &ShownUri(consent_link))
            .finish()
    }
}
