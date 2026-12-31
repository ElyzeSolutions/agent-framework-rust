//! What the caller of the agent sees of the events of the workflow.

use std::collections::HashMap;

use agent_framework_core::AgentInfo;
use agent_framework_core::types::{
    AgentResponse, AgentResponseJoiner, AgentResponseUpdate, Content, Error, ErrorKind, Message,
    Raw, Result, Role, merge_properties,
};
use uuid::Uuid;

use super::output::{Output, is_internal, visible};
use crate::checkpoint::time;
use crate::{RequestInfo, WorkflowEvent};

/// Turns events into updates, and collects the whole answer.
pub(super) struct Show {
    name: Option<String>,
    response_id: String,
    /// The roles that a stream said for its messages. A later part can leave out the role.
    roles: HashMap<Option<String>, Role>,
    answer: Answer,
    ask: fn(&RequestInfo) -> Content,
    /// The reader wants to know when a step begins and ends.
    pub(super) steps: bool,
}

enum Answer {
    /// The reader wants a stream, and the answer is what the updates give together.
    Joined(AgentResponseJoiner),
    /// Agents give whole answers, and their messages stay as they are.
    Whole(AgentResponse, Option<Error>),
}

impl Show {
    pub(super) fn new(
        info: &AgentInfo,
        is_streamed: bool,
        ask: fn(&RequestInfo) -> Content,
    ) -> Self {
        let response_id = Uuid::new_v4().to_string();
        let answer = if is_streamed {
            Answer::Joined(AgentResponseJoiner::new())
        } else {
            let answer = AgentResponse {
                response_id: Some(response_id.clone()),
                ..AgentResponse::default()
            };
            Answer::Whole(answer, None)
        };
        Self {
            name: info.name.as_deref().map(str::to_owned),
            response_id,
            roles: HashMap::new(),
            answer,
            ask,
            steps: false,
        }
    }

    /// The updates for one event. Most events are only for a reader of the workflow itself.
    pub(super) fn event(&mut self, event: &WorkflowEvent) -> Result<Vec<AgentResponseUpdate>> {
        let updates = match event {
            WorkflowEvent::Request(request) => vec![self.request(request)],
            WorkflowEvent::Output { executor_id, data } => {
                self.output(executor_id, Output::read(data)?, "Output")
            }
            WorkflowEvent::Intermediate { executor_id, data } => {
                self.output(executor_id, Output::read(data)?, "Intermediate")
            }
            WorkflowEvent::ExecutorInvoked { .. }
            | WorkflowEvent::ExecutorCompleted { .. }
            | WorkflowEvent::ExecutorFailed { .. }
                if self.steps =>
            {
                // Only for the reader: the answer does not have it.
                return Ok(vec![self.step(event)]);
            }
            _ => Vec::new(),
        };
        if let Answer::Joined(joiner) = &mut self.answer {
            for update in &updates {
                joiner.push(update.clone())?;
            }
        }
        Ok(updates)
    }

    /// The whole answer.
    pub(super) fn finish(self) -> Result<AgentResponse> {
        match self.answer {
            Answer::Joined(joiner) => joiner.finish(),
            Answer::Whole(_, Some(error)) => Err(error),
            Answer::Whole(answer, None) => Ok(answer),
        }
    }

    fn step(&self, event: &WorkflowEvent) -> AgentResponseUpdate {
        AgentResponseUpdate {
            response_id: Some(self.response_id.clone()),
            created_at: Some(time::now()),
            raw: Raw::new(event.clone()),
            ..AgentResponseUpdate::new(Vec::new())
        }
    }

    fn request(&mut self, request: &RequestInfo) -> AgentResponseUpdate {
        let raw = Raw::new(request.clone());
        let content = (self.ask)(request);
        let id = Uuid::new_v4().to_string();
        if let Answer::Whole(answer, _) = &mut self.answer {
            let mut message = Message::new(Role::ASSISTANT, vec![content.clone()])
                .with_author(&request.source_executor_id)
                .with_id(&id);
            message.raw = raw.clone();
            answer.messages.push(message);
            answer.raw.append(raw.clone());
        }
        self.update(vec![content], self.name.clone(), id, raw)
    }

    fn output(
        &mut self,
        executor_id: &str,
        output: Output,
        label: &str,
    ) -> Vec<AgentResponseUpdate> {
        match output {
            Output::Update(update) => {
                if let Answer::Whole(_, error) = &mut self.answer {
                    let text = format!(
                        "{label} event with AgentResponseUpdate data cannot be emitted in non-streaming mode. Please ensure executors \
                         emit AgentResponse for non-streaming workflows."
                    );
                    error.get_or_insert_with(|| Error::new(ErrorKind::AgentInvalidRequest, text));
                    return Vec::new();
                }
                self.part(executor_id, update).into_iter().collect()
            }
            Output::Response(mut response) => {
                response.messages = visible(response.messages);
                self.collect(&response);
                self.response(executor_id, &response)
            }
            Output::Messages(messages) => {
                let messages = visible(messages);
                let mut response = AgentResponse::default();
                for message in &messages {
                    response.raw.append(message.raw.clone());
                }
                response.messages = messages;
                self.collect(&response);
                self.response(executor_id, &response)
            }
            Output::Contents(contents, data) => {
                if contents.is_empty() {
                    return Vec::new();
                }
                let id = Uuid::new_v4().to_string();
                let message = Message::new(Role::ASSISTANT, contents.clone());
                let mut message = message.with_author(executor_id).with_id(&id);
                let raw = Raw::new(data);
                message.raw = raw.clone();
                self.collect(&AgentResponse {
                    raw: raw.clone(),
                    ..AgentResponse::new(vec![message])
                });
                vec![self.update(contents, Some(executor_id.to_owned()), id, raw)]
            }
        }
    }

    /// Adds an answer to the whole answer. The last value counts, as in a stream.
    fn collect(&mut self, response: &AgentResponse) {
        let Answer::Whole(answer, _) = &mut self.answer else {
            return;
        };
        answer.messages.extend(response.messages.iter().cloned());
        if !response.messages.is_empty() {
            answer.raw.append(response.raw.clone());
        }
        if let Some(usage) = &response.usage_details {
            let total = answer.usage_details.get_or_insert_default();
            total.add_tracked(usage, &mut answer.unmeasured_usage_counts);
        }
        let key = |time: &Option<String>| time.as_deref().and_then(time::parse);
        if key(&response.created_at) > key(&answer.created_at) || answer.created_at.is_none() {
            answer.created_at.clone_from(&response.created_at);
        }
        if response.agent_id.is_some() {
            answer.agent_id.clone_from(&response.agent_id);
        }
        if response.finish_reason.is_some() {
            answer.finish_reason.clone_from(&response.finish_reason);
        }
        answer.operation_state = response.operation_state;
        answer
            .continuation_token
            .clone_from(&response.continuation_token);
        merge_properties(
            &mut answer.additional_properties,
            response.additional_properties.clone(),
            true,
        );
    }

    /// One part of a streamed answer, when it is for the caller.
    fn part(
        &mut self,
        executor_id: &str,
        mut update: AgentResponseUpdate,
    ) -> Option<AgentResponseUpdate> {
        if let Some(role) = &update.role {
            self.roles.insert(update.message_id.clone(), role.clone());
        }
        let role = self.roles.get(&update.message_id);
        if role.is_some_and(|role| *role != Role::ASSISTANT) || is_internal(&update.contents) {
            return None;
        }
        name_author(&mut update, executor_id);
        Some(update)
    }

    /// The updates for a whole answer: one for each message. What belongs to the whole answer is in the last one.
    fn response(&self, executor_id: &str, response: &AgentResponse) -> Vec<AgentResponseUpdate> {
        let has_messages = !response.messages.is_empty();
        if !has_messages && response.usage_details.is_none() {
            return Vec::new();
        }
        let mut updates = response.to_updates();
        for (update, message) in updates.iter_mut().zip(&response.messages) {
            name_author(update, executor_id);
            update.message_id.get_or_insert_with(new_id);
            update.raw = message.raw.clone();
        }
        let last = updates.len().saturating_sub(1);
        for (index, update) in updates.iter_mut().enumerate() {
            if index < last {
                update.agent_id = None;
            }
            update
                .response_id
                .get_or_insert_with(|| self.response_id.clone());
            update.created_at.get_or_insert_with(time::now);
        }
        updates
    }

    fn update(
        &self,
        contents: Vec<Content>,
        author_name: Option<String>,
        message_id: String,
        raw: Raw,
    ) -> AgentResponseUpdate {
        AgentResponseUpdate {
            role: Some(Role::ASSISTANT),
            author_name,
            response_id: Some(self.response_id.clone()),
            message_id: Some(message_id),
            created_at: Some(time::now()),
            raw,
            ..AgentResponseUpdate::new(contents)
        }
    }
}

fn new_id() -> String {
    Uuid::new_v4().to_string()
}

fn name_author(update: &mut AgentResponseUpdate, executor_id: &str) {
    if update.author_name.as_deref().unwrap_or_default().is_empty() {
        update.author_name = Some(executor_id.to_owned());
    }
}
