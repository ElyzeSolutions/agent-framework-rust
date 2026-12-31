//! Reads what another agent sends, one item after the other.

use a2a::{
    Message as WireMessage, StreamResponse, TaskArtifactUpdateEvent, TaskState,
    TaskStatusUpdateEvent,
};
use agent_framework_core::AgentInfo;
use agent_framework_core::types::{
    AgentResponseUpdate, JsonMap, MergeMode, OperationState, Raw, Result, Role,
};
use uuid::Uuid;

use super::input_request::input_request;
use crate::convert::{TaskToken, contents_from_parts, joined, properties, role_of};

/// Makes updates of the items of one run.
pub(super) struct Reader {
    /// Who answers.
    pub agent: AgentInfo,
    /// The caller does not wait for the end of a task. It gets a token to come back.
    pub background: bool,
    /// The caller reads the answer while it grows, so it also sees what a task says on its way.
    pub streamed: bool,
    /// Stands for the id of a question that has none.
    pub occurrence: String,
}

/// An update that is not complete yet.
pub(super) struct Draft {
    pub role: Role,
    pub response_id: String,
    pub message_id: Option<String>,
    pub metadata: JsonMap,
    pub raw: Raw,
}

impl Reader {
    pub(super) fn update(&self, draft: Draft) -> AgentResponseUpdate {
        AgentResponseUpdate {
            role: Some(draft.role),
            response_id: Some(draft.response_id),
            message_id: draft.message_id.filter(|id| !id.is_empty()),
            author_name: self.agent.name.as_deref().map(str::to_owned),
            agent_id: Some(self.agent.id.to_string()),
            additional_properties: properties(draft.metadata),
            raw: draft.raw,
            ..AgentResponseUpdate::default()
        }
    }

    /// Marks an update of a task that still works. Only a caller that does not wait gets the token.
    pub(super) fn in_progress(
        &self,
        mut update: AgentResponseUpdate,
        task_id: &str,
        context_id: &str,
    ) -> AgentResponseUpdate {
        if self.background {
            let token = TaskToken {
                task_id: task_id.to_owned(),
                context_id: context_id.to_owned(),
            };
            update.continuation_token = Some(token.into());
            update.operation_state = Some(OperationState::InProgress);
        }
        update
    }

    /// An answer without a task. It always is one of the agent: with another role its text would look like words of the user in the
    /// next run. The Python version takes the role that the other agent wrote.
    pub(super) fn message(&self, message: WireMessage) -> Result<AgentResponseUpdate> {
        let contents = contents_from_parts(&message.parts, Some(MergeMode::Replace))?;
        let id = message.message_id.clone();
        let mut update = self.update(Draft {
            role: Role::ASSISTANT,
            response_id: if id.is_empty() {
                Uuid::new_v4().to_string()
            } else {
                id.clone()
            },
            message_id: Some(id),
            metadata: joined([&message.metadata]),
            raw: Raw::new(message),
        });
        update.contents = contents;
        update.merge_mode = Some(MergeMode::Replace);
        Ok(update)
    }

    /// A part of an artifact. There is no update without contents.
    pub(super) fn artifact(
        &self,
        event: TaskArtifactUpdateEvent,
    ) -> Result<Option<AgentResponseUpdate>> {
        let mode = if event.append == Some(true) {
            MergeMode::Append
        } else {
            MergeMode::Replace
        };
        let contents = contents_from_parts(&event.artifact.parts, Some(mode))?;
        if contents.is_empty() {
            return Ok(None);
        }
        let mut update = self.update(Draft {
            role: Role::ASSISTANT,
            response_id: event.task_id.clone(),
            message_id: Some(event.artifact.artifact_id.clone()),
            metadata: joined([&event.artifact.metadata, &event.metadata]),
            raw: Raw::new(event),
        });
        update.contents = contents;
        update.merge_mode = Some(mode);
        // The first item of the task gave the token already.
        if self.background {
            update.operation_state = Some(OperationState::InProgress);
        }
        Ok(Some(update))
    }

    /// A new state of a task. What a working task says on its way stays inside: it is no part of the answer.
    pub(super) fn status(
        &self,
        event: TaskStatusUpdateEvent,
    ) -> Result<Option<AgentResponseUpdate>> {
        let state = event.status.state.clone();
        let is_question = state == TaskState::InputRequired;
        let message = event.status.message.as_ref();
        let message = message.filter(|message| !message.parts.is_empty());
        // The other agent waits for a login. Nobody would know it without the text.
        let is_login = state == TaskState::AuthRequired && message.is_some();
        let is_end = state.is_terminal() && (message.is_some() || self.background);
        if !(is_question || is_login || is_end) {
            return Ok(None);
        }
        let contents = if is_question {
            vec![input_request(
                &self.agent.id,
                &event.task_id,
                message,
                &self.occurrence,
            )?]
        } else {
            let parts = message.map_or(&[][..], |message| &message.parts);
            contents_from_parts(parts, Some(MergeMode::Replace))?
        };
        let of_message = message.and_then(|message| message.metadata.clone());
        let mut update = self.update(Draft {
            role: message.map_or(Role::ASSISTANT, |message| role_of(&message.role)),
            response_id: event.task_id.clone(),
            message_id: message.map(|message| message.message_id.clone()),
            metadata: joined([&of_message, &event.metadata]),
            raw: Raw::default(),
        });
        update.merge_mode = (!is_question && !contents.is_empty()).then_some(MergeMode::Replace);
        update.contents = contents;
        let mut update = if state.is_terminal() {
            update.operation_state = Some(OperationState::Terminal);
            update
        } else {
            self.in_progress(update, &event.task_id, &event.context_id)
        };
        update.raw = Raw::new(event);
        Ok(Some(update))
    }
}

/// The conversation, the task and the state that an item names.
pub(super) fn place_of(item: &StreamResponse) -> (&str, Option<&str>, Option<&TaskState>) {
    match item {
        // A message is the whole answer. A task that it names is not one to go on with.
        StreamResponse::Message(message) => (
            message.context_id.as_deref().unwrap_or_default(),
            None,
            None,
        ),
        StreamResponse::Task(task) => (&task.context_id, Some(&task.id), Some(&task.status.state)),
        StreamResponse::StatusUpdate(event) => (
            &event.context_id,
            Some(&event.task_id),
            Some(&event.status.state),
        ),
        StreamResponse::ArtifactUpdate(event) => (&event.context_id, Some(&event.task_id), None),
    }
}
