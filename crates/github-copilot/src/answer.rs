//! The answer that grows.

use std::collections::HashSet;

use agent_framework_core::AgentInfo;
use agent_framework_core::types::{
    AgentResponse, AgentResponseJoiner, AgentResponseUpdate, Content, FinishReason, Result, Role,
};
use copilot_sdk::SessionEvent;

use crate::events::{Whole, is_inner, text};

pub(crate) struct Answer<'a> {
    agent: &'a AgentInfo,
    is_streamed: bool,
    /// The answer has the form of a schema. The texts of the inner agents do not have it.
    is_structured: bool,
    joiner: AgentResponseJoiner,
    /// The last message of the main agent. It is the whole answer of a run without a stream.
    last: Option<Whole>,
    /// The messages that came in parts.
    in_parts: HashSet<String>,
}

impl<'a> Answer<'a> {
    pub(crate) fn new(agent: &'a AgentInfo, is_streamed: bool, is_structured: bool) -> Self {
        Self {
            agent,
            is_streamed,
            is_structured,
            joiner: AgentResponseJoiner::new(),
            last: None,
            in_parts: HashSet::new(),
        }
    }

    /// Adds a part. The result is for the reader of a stream.
    pub(crate) fn part(
        &mut self,
        part: AgentResponseUpdate,
        event: &SessionEvent,
    ) -> Result<AgentResponseUpdate> {
        if event.event_type == "assistant.message_delta" {
            let id = text(&event.data, "messageId").unwrap_or_default();
            if !self.in_parts.contains(id) {
                self.in_parts.insert(id.to_owned());
            }
        }
        let part = self.signed(part);
        let counts = if self.is_streamed {
            !(self.is_structured && is_inner(event))
        } else {
            // Only the last message is the answer, and its counts are the ones of all model calls.
            event.event_type == "assistant.usage"
        };
        if counts {
            self.joiner.push(part.clone())?;
        }
        Ok(part)
    }

    /// Adds a whole message. In a stream its parts came before, but Copilot can leave them out.
    pub(crate) fn message(&mut self, message: Whole) -> Result<Option<AgentResponseUpdate>> {
        if message.is_inner {
            return Ok(None);
        }
        if !self.is_streamed {
            self.last = Some(message);
            return Ok(None);
        }
        let id = message.id.as_deref().unwrap_or_default();
        if message.text.is_empty() || self.in_parts.contains(id) {
            return Ok(None);
        }
        let part = self.signed(message.part());
        self.joiner.push(part.clone())?;
        Ok(Some(part))
    }

    /// Ends the answer. The questions for a person are its last part.
    pub(crate) fn end(&mut self, questions: Vec<Content>) -> Result<Option<AgentResponseUpdate>> {
        if let Some(message) = self.last.take() {
            let part = self.signed(message.part());
            self.joiner.push(part)?;
        }
        if questions.is_empty() {
            return Ok(None);
        }
        let part = self.signed(AgentResponseUpdate {
            role: Some(Role::ASSISTANT),
            finish_reason: Some(FinishReason::TOOL_CALLS),
            ..AgentResponseUpdate::new(questions)
        });
        self.joiner.push(part.clone())?;
        Ok(Some(part))
    }

    fn signed(&self, mut part: AgentResponseUpdate) -> AgentResponseUpdate {
        part.agent_id = Some(self.agent.id.to_string());
        if part.role == Some(Role::ASSISTANT) {
            part.author_name = self.agent.name.as_deref().map(str::to_owned);
        }
        part
    }

    pub(crate) fn finish(self) -> Result<AgentResponse> {
        let mut answer = self.joiner.finish()?;
        answer.agent_id = Some(self.agent.id.to_string());
        Ok(answer)
    }
}
