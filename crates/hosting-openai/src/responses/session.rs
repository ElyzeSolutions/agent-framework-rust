//! Which older answer or conversation a request goes on with.

use agent_framework_core::types::JsonMap;
use agent_framework_hosting::HostResult;
use serde_json::Value;

use crate::input::{filled, wrong};

/// What a request goes on with. The id comes from the caller: it says which one, never whether the caller may read it.
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Continuation {
    /// After this answer (`previous_response_id`). Two requests can go on after the same one.
    Response(String),
    /// In this conversation, after its last answer.
    Conversation(String),
}

impl Continuation {
    /// The id of the answer or of the conversation.
    #[must_use]
    pub fn id(&self) -> &str {
        match self {
            Self::Response(id) | Self::Conversation(id) => id,
        }
    }

    /// Whether this is a conversation.
    #[must_use]
    pub fn is_conversation(&self) -> bool {
        matches!(self, Self::Conversation(_))
    }
}

/// Reads what the request goes on with. `None`: it starts something new.
///
/// Another form of an id than the one of the service gives a warning in the log.
///
/// # Errors
///
/// A field has a wrong form, or there are two of them.
pub fn responses_session_id(body: &JsonMap) -> HostResult<Option<Continuation>> {
    let found = read(body)?;
    if body.get("conversation_id").is_some_and(|id| !id.is_null()) {
        tracing::warn!(
            "`conversation_id` is deprecated; use the OpenAI Responses `conversation` field instead."
        );
    }
    let (field, prefix) = match &found {
        Some(Continuation::Response(_)) => ("previous_response_id", "resp_"),
        Some(Continuation::Conversation(_)) => ("conversation", "conv_"),
        None => return Ok(None),
    };
    if found
        .as_ref()
        .is_some_and(|found| !found.id().starts_with(prefix))
    {
        // Safe in a log: `field` and `prefix` are two of the words above, and not the value of the caller.
        tracing::warn!(
            "`{field}` does not use the OpenAI Responses `{prefix}` prefix; continuing with the supplied value."
        );
    }
    Ok(found)
}

/// The same without the warnings.
pub(crate) fn read(body: &JsonMap) -> HostResult<Option<Continuation>> {
    let given = |key: &str| body.get(key).filter(|value| !value.is_null());
    let response = given("previous_response_id");
    let conversation = given("conversation");
    let old = given("conversation_id");
    match (response, conversation, old) {
        (None, None, None) => Ok(None),
        (Some(id), None, None) => {
            let text = || "`previous_response_id` must be a non-empty string".to_owned();
            let id = filled(Some(id), text)?.to_owned();
            Ok(Some(Continuation::Response(id)))
        }
        (None, Some(id), None) => {
            let text = || {
                "`conversation` must be a non-empty string or an object with a non-empty string `id`"
                    .to_owned()
            };
            let id = if let Value::Object(fields) = id {
                fields.get("id")
            } else {
                Some(id)
            };
            let id = filled(id, text)?.to_owned();
            Ok(Some(Continuation::Conversation(id)))
        }
        (None, None, Some(id)) => {
            let text = || "`conversation_id` must be a non-empty string".to_owned();
            let id = filled(Some(id), text)?.to_owned();
            Ok(Some(Continuation::Conversation(id)))
        }
        _ => Err(wrong(
            "`previous_response_id`, `conversation`, and `conversation_id` are mutually exclusive",
        )),
    }
}
