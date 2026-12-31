//! What the cache keeps, and what it must not keep.

use std::collections::BTreeSet;

use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Content, ContentKind, FinishReason, JsonMap, OperationState,
};
use serde::{Deserialize, Serialize};

/// One answer as it is in the store.
#[derive(Serialize, Deserialize)]
pub(super) struct Entry {
    response: ChatResponse,
    // The saved form of an answer has no place for these two.
    #[serde(default, skip_serializing_if = "JsonMap::is_empty")]
    additional_properties: JsonMap,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    unmeasured: BTreeSet<String>,
    /// The parts as they came, when the client keeps them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    updates: Option<Vec<ChatResponseUpdate>>,
}

impl Entry {
    pub(super) fn new(response: &ChatResponse, updates: Option<Vec<ChatResponseUpdate>>) -> Self {
        Self {
            additional_properties: response.additional_properties.clone(),
            unmeasured: response.unmeasured_usage_counts.clone(),
            response: response.clone(),
            updates,
        }
    }

    /// The answer, and its parts when they were kept.
    pub(super) fn open(self) -> (ChatResponse, Option<Vec<ChatResponseUpdate>>) {
        let mut response = self.response;
        response.additional_properties = self.additional_properties;
        response.unmeasured_usage_counts = self.unmeasured;
        (response, self.updates)
    }
}

/// True for a finished and good answer that belongs to nobody but its request.
///
/// - A cut answer, a refusal, a stop of a content filter and an error are not good.
/// - An unknown reason for the end can mean each of them.
/// - An answer that names a conversation of the service is one state of it. Who gets it again would write into the conversation of
///   somebody else.
/// - A question to a person, for example an approval of the service, counts one time.
pub(super) fn can_keep(response: &ChatResponse) -> bool {
    let is_whole = response
        .finish_reason
        .as_ref()
        .is_none_or(|reason| [FinishReason::STOP, FinishReason::TOOL_CALLS].contains(reason));
    let mut contents = response
        .messages
        .iter()
        .flat_map(|message| &message.contents)
        .peekable();
    is_whole
        && response.conversation_id.is_none()
        && response.continuation_token.is_none()
        && response.operation_state != Some(OperationState::InProgress)
        && contents.peek().is_some()
        && contents.all(is_good)
}

fn is_good(content: &Content) -> bool {
    !content.is_refusal()
        && !content.user_input_request
        && !matches!(content.kind, ContentKind::Error(_))
}
