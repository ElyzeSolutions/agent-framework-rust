//! From updates to an answer, and back.

use std::mem::take;

use crate::{
    AgentResponse, AgentResponseUpdate, ChatResponse, ChatResponseUpdate, Content, OperationState,
    Result, Role, merge_properties,
};

use super::calls::Calls;
use super::finish::finish;
use super::message::{MessagePart, Target};

macro_rules! joiner {
    ($(#[$about:meta])* $joiner:ident, $response:ident, $update:ident, $id:ident) => {
        $(#[$about])*
        ///
        /// It takes one update after the other and moves the data out of it, so a long stream costs no copies.
        #[derive(Debug, Clone, Default)]
        pub struct $joiner {
            response: $response,
            /// The function calls of the last message.
            calls: Calls,
        }

        impl $joiner {
            /// A joiner before the first update.
            #[must_use]
            pub fn new() -> Self {
                Self::default()
            }

            /// Adds the next update.
            ///
            /// # Errors
            ///
            /// [`InvalidType`](crate::ErrorKind::InvalidType): one part of a function call has its arguments as text and another
            /// part has them as an object. The answer so far stays; the rest of this update is lost.
            pub fn push(&mut self, update: $update) -> Result<()> {
                let response = &mut self.response;
                let part = MessagePart {
                    contents: update.contents,
                    role: update.role,
                    author_name: update.author_name,
                    message_id: update.message_id,
                    phase: update.phase,
                    merge_mode: update.merge_mode,
                };
                part.apply(&mut Target {
                    messages: &mut response.messages,
                    usage: &mut response.usage_details,
                    unmeasured: &mut response.unmeasured_usage_counts,
                    calls: &mut self.calls,
                })?;
                if let Some(id) = update.response_id.filter(|id| !id.is_empty()) {
                    response.response_id = Some(id);
                }
                // The last value wins, but an absent value removes nothing.
                response.$id = update.$id.or(take(&mut response.$id));
                response.model = update.model.or(take(&mut response.model));
                response.created_at = update.created_at.or(take(&mut response.created_at));
                response.finish_reason = update.finish_reason.or(take(&mut response.finish_reason));
                if let Some(properties) = update.additional_properties {
                    merge_properties(&mut response.additional_properties, properties, true);
                }
                response.raw.append(update.raw);
                response.operation_state = update.operation_state;
                response.continuation_token = match update.operation_state {
                    Some(OperationState::Terminal) => None,
                    Some(OperationState::InProgress) => {
                        update.continuation_token.or(take(&mut response.continuation_token))
                    }
                    // A provider without a state says with the token alone whether the work goes on.
                    None => update.continuation_token,
                };
                Ok(())
            }

            /// The answer so far. Its texts are still in parts.
            #[must_use]
            pub fn response(&self) -> &$response {
                &self.response
            }

            /// Ends the stream and gives the whole answer.
            ///
            /// Neighbor texts become one text, and messages without contents go away.
            ///
            /// # Errors
            ///
            /// Two function calls with the same framework id do not join.
            pub fn finish(mut self) -> Result<$response> {
                finish(&mut self.response.messages)?;
                Ok(self.response)
            }
        }

        /// Goes on with an answer that exists already.
        impl From<$response> for $joiner {
            fn from(response: $response) -> Self {
                let last = response.messages.last();
                let calls = last.map(|message| Calls::of(&message.contents));
                Self { calls: calls.unwrap_or_default(), response }
            }
        }

        impl $response {
            /// Joins all updates of a stream into the whole answer.
            ///
            /// # Errors
            ///
            /// Two parts of one function call do not join.
            pub fn from_updates(updates: impl IntoIterator<Item = $update>) -> Result<Self> {
                let mut joiner = $joiner::new();
                updates.into_iter().try_for_each(|update| joiner.push(update))?;
                joiner.finish()
            }

            /// Splits the answer into updates, one for each message and always at least one.
            ///
            /// What belongs to the whole answer is in the last update. [`Self::from_updates`] gives the same answer again, with three
            /// limits: an update has no open properties of its message, a count that was not measured comes back as measured, and neighbor
            /// messages with the same role and without ids and authors become one.
            #[must_use]
            pub fn to_updates(&self) -> Vec<$update> {
                let empty = $update {
                    response_id: self.response_id.clone(),
                    $id: self.$id.clone(),
                    model: self.model.clone(),
                    created_at: self.created_at.clone(),
                    ..$update::default()
                };
                let mut updates: Vec<_> = self.messages.iter().map(|message| $update {
                    contents: message.contents.clone(),
                    role: Some(message.role.clone()),
                    author_name: message.author_name.clone(),
                    message_id: message.message_id.clone(),
                    phase: message.phase(),
                    ..empty.clone()
                }).collect();
                let last = updates.pop();
                let mut last = last.unwrap_or($update { role: Some(Role::ASSISTANT), ..empty });
                last.finish_reason.clone_from(&self.finish_reason);
                last.continuation_token.clone_from(&self.continuation_token);
                last.operation_state = self.operation_state;
                if !self.additional_properties.is_empty() {
                    last.additional_properties = Some(self.additional_properties.clone());
                }
                last.contents.extend(self.usage_details.clone().map(Content::usage));
                updates.push(last);
                updates
            }
        }
    };
}

joiner! {
    /// Joins the updates of a model into one answer.
    ///
    /// ```
    /// use agent_framework_types::{ChatResponseJoiner, ChatResponseUpdate};
    ///
    /// let mut joiner = ChatResponseJoiner::new();
    /// for text in ["Hel", "lo"] {
    ///     joiner.push(ChatResponseUpdate::text_part(text))?;
    /// }
    /// assert_eq!(joiner.finish()?.text(), "Hello");
    /// # Ok::<(), agent_framework_types::Error>(())
    /// ```
    ChatResponseJoiner, ChatResponse, ChatResponseUpdate, conversation_id
}

joiner! {
    /// Joins the updates of an agent into one answer.
    AgentResponseJoiner, AgentResponse, AgentResponseUpdate, agent_id
}
