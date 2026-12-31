//! Reads a whole task.

use std::collections::HashSet;
use std::sync::Arc;

use a2a::{Artifact, Message as WireMessage, Role as WireRole, Task, TaskState};
use agent_framework_core::types::{
    AgentResponseUpdate, JsonMap, MergeMode, OperationState, Raw, Result, Role,
};

use super::input_request::input_request;
use super::items::{Draft, Reader};
use crate::convert::{contents_from_parts, joined, role_of};

/// What the reader of a run saw of a task before the task itself came.
#[derive(Default)]
pub(super) struct Seen {
    /// Artifacts that came in parts.
    pub artifacts: HashSet<String>,
    /// The text of its last state.
    pub end_text: bool,
}

impl Reader {
    /// Makes the updates of a task. A task that ended gives its artifacts, or else its last message.
    pub(super) fn task(&self, task: Task, seen: &Seen) -> Result<Vec<AgentResponseUpdate>> {
        let task = Arc::new(task);
        let state = &task.status.state;
        if state.is_terminal() {
            return self.ended(&task, seen);
        }
        let message = task.status.message.as_ref();
        let message = message.filter(|message| !message.parts.is_empty());
        if *state == TaskState::InputRequired {
            let role = message.map_or(Role::ASSISTANT, |message| role_of(&message.role));
            let mut update = self.update(draft(&task, role, None, JsonMap::new()));
            let request = input_request(&self.agent.id, &task.id, message, &self.occurrence)?;
            update.contents = vec![request];
            return Ok(vec![self.in_progress(update, &task.id, &task.context_id)]);
        }
        if *state == TaskState::Unspecified {
            return Ok(Vec::new());
        }
        let is_login = *state == TaskState::AuthRequired;
        let is_shown = is_login || self.streamed && !self.background;
        let message = message.filter(|_| is_shown);
        if message.is_none() && !self.background {
            return Ok(Vec::new());
        }
        let role = message.map_or(Role::ASSISTANT, |message| role_of(&message.role));
        let mut update = self.update(draft(&task, role, None, JsonMap::new()));
        if let Some(message) = message {
            update.contents = contents_from_parts(&message.parts, Some(MergeMode::Replace))?;
        }
        Ok(vec![self.in_progress(update, &task.id, &task.context_id)])
    }

    fn ended(&self, task: &Arc<Task>, seen: &Seen) -> Result<Vec<AgentResponseUpdate>> {
        let artifacts = task.artifacts.as_deref().unwrap_or_default();
        let mut updates = Vec::new();
        for artifact in artifacts {
            if !seen.artifacts.contains(&artifact.artifact_id) {
                updates.push(self.whole_artifact(task, artifact)?);
            }
        }
        let reason = task.status.message.as_ref();
        let last = last_words(task).filter(|_| artifacts.is_empty());
        // The history can end with the reason. It is shown one time, and not again when it came with the last state.
        let is_reason = last.zip(reason).is_some_and(|(one, two)| is_same(one, two));
        if let Some(last) = last.filter(|_| !(is_reason && seen.end_text)) {
            let role = role_of(&last.role);
            let mut update = self.update(draft(task, role, None, joined([&last.metadata])));
            update.contents = contents_from_parts(&last.parts, None)?;
            updates.push(update);
        }
        let reason = reason.filter(|reason| !reason.parts.is_empty());
        // A completed task has its answer elsewhere. The Python version also loses the reason of the other ones.
        let is_open = task.status.state != TaskState::Completed && !seen.end_text && !is_reason;
        if let Some(reason) = reason.filter(|_| is_open) {
            let id = Some(reason.message_id.clone());
            let role = Role::ASSISTANT;
            let mut update = self.update(draft(task, role, id, joined([&reason.metadata])));
            update.contents = contents_from_parts(&reason.parts, None)?;
            updates.push(update);
        }
        // The reader has all artifacts. A caller with a token must still hear that the task ended.
        if updates.is_empty() && (artifacts.is_empty() || self.background) {
            updates.push(self.update(draft(task, Role::ASSISTANT, None, JsonMap::new())));
        }
        if let Some(last) = updates.last_mut() {
            last.operation_state = Some(OperationState::Terminal);
        }
        Ok(updates)
    }

    fn whole_artifact(&self, task: &Arc<Task>, artifact: &Artifact) -> Result<AgentResponseUpdate> {
        let id = Some(artifact.artifact_id.clone());
        let metadata = joined([&artifact.metadata]);
        let mut update = self.update(draft(task, Role::ASSISTANT, id, metadata));
        update.contents = contents_from_parts(&artifact.parts, None)?;
        Ok(update)
    }
}

/// The last message of the task, when the agent said it. The Python version also takes the question of the caller, and gives it back as
/// the answer.
fn last_words(task: &Task) -> Option<&WireMessage> {
    let last = task.history.as_deref()?.last();
    last.filter(|last| last.role != WireRole::User)
}

/// The same message two times. Not each agent gives its messages an id.
fn is_same(one: &WireMessage, two: &WireMessage) -> bool {
    if one.message_id.is_empty() && two.message_id.is_empty() {
        return one.parts == two.parts;
    }
    one.message_id == two.message_id
}

/// The metadata of the task wins over the one of its part.
fn draft(task: &Arc<Task>, role: Role, message_id: Option<String>, metadata: JsonMap) -> Draft {
    let mut metadata = metadata;
    metadata.extend(joined([&task.metadata]));
    let raw: Arc<Task> = Arc::clone(task);
    Draft {
        role,
        response_id: task.id.clone(),
        message_id,
        metadata,
        raw: Raw::shared(raw),
    }
}
