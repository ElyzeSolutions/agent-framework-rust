//! Parts of an answer that arrive one after the other.

use std::fmt;

use serde::{Deserialize, Serialize};

use crate::content::read_contents;
use crate::{
    Content, ContinuationToken, FinishReason, JsonMap, MergeMode, OperationState, Phase, Raw, Role,
    TextPlace, ToolProgress,
};

macro_rules! update {
    ($(#[$about:meta])* $name:ident, $tag:literal, $(#[$id_about:meta])* $id:ident) => {
        $(#[$about])*
        #[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
        #[serde(tag = "type", rename = $tag)]
        pub struct $name {
            /// New parts of the message.
            #[serde(default, deserialize_with = "read_contents")]
            pub contents: Vec<Content>,
            /// Who writes.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub role: Option<Role>,
            /// The name of the author.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub author_name: Option<String>,
            /// The id of the answer.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub response_id: Option<String>,
            /// The id of the message. Another id starts another message.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub message_id: Option<String>,
            /// What the text is for, when the model says it. The message keeps it.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub phase: Option<Phase>,
            /// Where the text belongs, and whether it ends here.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub place: Option<TextPlace>,
            /// How far a tool is. It is only for the reader: the answer does not have it.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub progress: Option<ToolProgress>,
            /// `Replace` removes the parts that the message has already.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub merge_mode: Option<MergeMode>,
            $(#[$id_about])*
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub $id: Option<String>,
            /// The model that writes.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub model: Option<String>,
            /// When the answer began.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub created_at: Option<String>,
            /// Why the model stopped.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub finish_reason: Option<FinishReason>,
            /// The work goes on at the provider. Send this back to continue.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub continuation_token: Option<ContinuationToken>,
            /// Whether work at the provider goes on. Clients set it.
            #[serde(default, rename = "_operation_state", skip_serializing_if = "Option::is_none")]
            pub operation_state: Option<OperationState>,
            /// JSON that goes to the whole answer.
            #[serde(default, skip_serializing_if = "Option::is_none")]
            pub additional_properties: Option<JsonMap>,
            /// What the provider gave. It is not in JSON.
            #[serde(skip)]
            pub raw: Raw,
        }

        impl $name {
            /// An update with these parts.
            #[must_use]
            pub fn new(contents: Vec<Content>) -> Self {
                Self { contents, ..Self::default() }
            }

            /// An update of the model with one text.
            pub fn text_part(text: impl Into<String>) -> Self {
                Self { role: Some(Role::ASSISTANT), ..Self::new(vec![Content::text(text)]) }
            }

            /// The texts of all `text` parts, with nothing between them.
            #[must_use]
            pub fn text(&self) -> String {
                self.contents.iter().filter_map(Content::as_text).collect()
            }

            /// True when it has a part of the answer. Metadata alone is none, and counts are none either.
            ///
            /// An agent can give its answer only at the end. So a host that showed no such update shows the whole answer then.
            #[must_use]
            pub fn has_answer(&self) -> bool {
                self.contents.iter().any(|content| content.as_usage().is_none())
            }

            /// The parts that a person or the host must answer.
            pub fn user_input_requests(&self) -> impl Iterator<Item = &Content> {
                self.contents.iter().filter(|content| content.user_input_request)
            }
        }

        /// The text of the update.
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.text())
            }
        }
    };
}

update! {
    /// A part of the answer of a model.
    ChatResponseUpdate, "chat_response_update",
    /// The id of the conversation at the provider.
    conversation_id
}

update! {
    /// A part of the answer of an agent.
    AgentResponseUpdate, "agent_response_update",
    /// The id of the agent that writes.
    agent_id
}

impl From<ChatResponseUpdate> for AgentResponseUpdate {
    /// The id of the conversation is not for the reader of an agent.
    fn from(update: ChatResponseUpdate) -> Self {
        Self {
            contents: update.contents,
            role: update.role,
            author_name: update.author_name,
            response_id: update.response_id,
            message_id: update.message_id,
            phase: update.phase,
            place: update.place,
            progress: update.progress,
            merge_mode: update.merge_mode,
            agent_id: None,
            model: update.model,
            created_at: update.created_at,
            finish_reason: update.finish_reason,
            continuation_token: update.continuation_token,
            operation_state: update.operation_state,
            additional_properties: update.additional_properties,
            raw: update.raw,
        }
    }
}

impl From<AgentResponseUpdate> for ChatResponseUpdate {
    /// For a program that wants the stream of an agent in the form of a model. The id of the agent has no place there.
    fn from(update: AgentResponseUpdate) -> Self {
        Self {
            contents: update.contents,
            role: update.role,
            author_name: update.author_name,
            response_id: update.response_id,
            message_id: update.message_id,
            phase: update.phase,
            place: update.place,
            progress: update.progress,
            merge_mode: update.merge_mode,
            conversation_id: None,
            model: update.model,
            created_at: update.created_at,
            finish_reason: update.finish_reason,
            continuation_token: update.continuation_token,
            operation_state: update.operation_state,
            additional_properties: update.additional_properties,
            raw: update.raw,
        }
    }
}

impl AgentResponseUpdate {
    /// An update of a model as an update of the agent with this name. An author that the update names already stays.
    #[must_use]
    pub fn from_chat(update: ChatResponseUpdate, agent_name: Option<&str>) -> Self {
        let mut update = Self::from(update);
        if update.author_name.as_deref().unwrap_or_default().is_empty() {
            update.author_name = agent_name.map(str::to_owned);
        }
        update
    }
}
