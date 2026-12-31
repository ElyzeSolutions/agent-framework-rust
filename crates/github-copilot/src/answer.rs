//! The answer that grows.

use std::collections::HashMap;

use agent_framework_core::AgentInfo;
use agent_framework_core::types::{
    AgentResponse, AgentResponseJoiner, AgentResponseUpdate, Content, FinishReason, MergeMode,
    Result, Role,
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
    /// What came of each message until now, by its id.
    known: HashMap<String, String>,
}

impl<'a> Answer<'a> {
    pub(crate) fn new(agent: &'a AgentInfo, is_streamed: bool, is_structured: bool) -> Self {
        Self {
            agent,
            is_streamed,
            is_structured,
            joiner: AgentResponseJoiner::new(),
            last: None,
            known: HashMap::new(),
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
            let new = text(&event.data, "deltaContent").unwrap_or_default();
            if let Some(known) = self.known.get_mut(id) {
                known.push_str(new);
            } else {
                self.known.insert(id.to_owned(), new.to_owned());
            }
        }
        let part = self.signed(part);
        let counts = if self.is_streamed {
            self.has_form(is_inner(event))
        } else {
            // Only the last message is the answer, and its counts are the ones of all model calls.
            event.event_type == "assistant.usage"
        };
        if counts {
            self.joiner.push(part.clone())?;
        }
        Ok(part)
    }

    /// Adds a whole message. In a stream its parts came before, but Copilot can leave out some of them, or all.
    pub(crate) fn message(&mut self, mut message: Whole) -> Result<Option<AgentResponseUpdate>> {
        if !self.is_streamed {
            if !message.is_inner {
                self.last = Some(message);
            }
            return Ok(None);
        }
        if message.text.is_empty() {
            return Ok(None);
        }
        let known = match &message.id {
            // The parts of an inner agent are in the stream, but not a message that came without parts.
            Some(id) if message.is_inner && !self.known.contains_key(id) => return Ok(None),
            Some(id) => self.known.insert(id.clone(), message.text.clone()),
            // The next message without an id is another one.
            None => self.known.remove(""),
        };
        if message.is_inner && known.is_none() {
            return Ok(None);
        }
        let known = known.unwrap_or_default();
        let rest = message.text.strip_prefix(known.as_str());
        if rest == Some("") {
            return Ok(None);
        }
        // When the parts say something else, the message counts.
        let mode = rest.is_none().then_some(MergeMode::Replace);
        if let Some(rest) = rest.map(str::to_owned) {
            message.text = rest;
        }
        let is_inner = message.is_inner;
        let mut part = self.signed(message.part());
        part.merge_mode = mode;
        if self.has_form(is_inner) {
            self.joiner.push(part.clone())?;
        }
        Ok(Some(part))
    }

    /// Whether a text of this agent belongs to the answer.
    fn has_form(&self, is_inner: bool) -> bool {
        !(self.is_structured && is_inner)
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
