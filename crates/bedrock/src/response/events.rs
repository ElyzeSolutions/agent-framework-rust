//! One event of a stream becomes one update.

use std::collections::BTreeMap;

use agent_framework_core::types::{
    ChatResponseUpdate, Content, FinishReason, MergeMode, Raw, ReasoningContent, Result, Role,
};
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use serde_json::Value;

use super::AnswerContext;
use super::contents::{
    call_id, citation, field, reasoning_id, redacted_reasoning, text, tool_name,
};
use super::errors::unreadable;
use super::facts;
use crate::object;

/// How far the answer is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum End {
    /// More must come.
    Open,
    /// The message is complete. Its cost can still come.
    Known,
    /// Nothing comes any more.
    Reached,
}

/// What the parser remembers between two events.
pub(super) struct Events {
    context: AnswerContext,
    /// The ids of the calls, by the number of their block.
    calls: BTreeMap<u64, String>,
    thoughts: BTreeMap<u64, Thought>,
    pub(super) end: End,
}

/// One block of reasoning that is open.
struct Thought {
    id: String,
    /// The bytes that only the service can read, so far.
    sealed: Vec<u8>,
}

impl Events {
    pub(super) fn new(context: AnswerContext) -> Self {
        Self {
            context,
            calls: BTreeMap::new(),
            thoughts: BTreeMap::new(),
            end: End::Open,
        }
    }

    /// Reads one event. `None`: it says nothing for the reader.
    pub(super) fn read(&mut self, name: &str, event: Value) -> Result<Option<ChatResponseUpdate>> {
        let block = field(&event, "contentBlockIndex").and_then(Value::as_u64);
        let block = block.unwrap_or_default();
        let mut finish_reason: Option<FinishReason> = None;
        let contents = match name {
            "contentBlockStart" => self.start(block, &event)?,
            "contentBlockDelta" => {
                let delta = field(&event, "delta").unwrap_or(&Value::Null);
                self.delta(block, delta)?
            }
            "contentBlockStop" => self.close(block).into_iter().collect(),
            "messageStop" => {
                self.end = End::Known;
                finish_reason = facts::finish_reason(field(&event, "stopReason"));
                // A block without its own end is complete now.
                let open: Vec<_> = self.thoughts.keys().copied().collect();
                open.into_iter()
                    .filter_map(|block| self.close(block))
                    .collect()
            }
            "metadata" => {
                if self.end == End::Known {
                    self.end = End::Reached;
                }
                let usage = facts::usage(field(&event, "usage"));
                let usage = usage.map(|it| Content::usage(it).with_merge_mode(MergeMode::Replace));
                usage.into_iter().collect()
            }
            _ => Vec::new(),
        };
        if contents.is_empty() && finish_reason.is_none() {
            return Ok(None);
        }
        let mut update = ChatResponseUpdate::new(contents);
        update.role = Some(Role::ASSISTANT);
        update.model = Some(self.context.model.clone());
        update.response_id.clone_from(&self.context.request_id);
        update.finish_reason = finish_reason;
        update.raw = Raw::new(object([(name, event)]));
        Ok(Some(update))
    }

    fn start(&mut self, block: u64, event: &Value) -> Result<Vec<Content>> {
        let start = field(event, "start").unwrap_or(&Value::Null);
        let Some(call) = field(start, "toolUse") else {
            return Ok(Vec::new());
        };
        let id = call_id(call);
        let content = Content::function_call(id.clone(), tool_name(call)?, "");
        self.calls.insert(block, id);
        Ok(vec![content.with_merge_mode(MergeMode::Append)])
    }

    fn delta(&mut self, block: u64, delta: &Value) -> Result<Vec<Content>> {
        let content = if let Some(text) = text(delta, "text") {
            (!text.is_empty()).then(|| Content::text(text))
        } else if let Some(call) = field(delta, "toolUse") {
            let id = self.calls.get(&block).ok_or_else(|| {
                unreadable("Bedrock sent the arguments of a tool call without its start.")
            })?;
            let part = text(call, "input").unwrap_or_default();
            Some(Content::function_call(id.clone(), "", part))
        } else if let Some(reasoning) = field(delta, "reasoningContent") {
            self.think(block, reasoning)?
        } else {
            field(delta, "citation").map(|it| Content::text("").with_annotation(citation(it)))
        };
        let content = content.map(|content| content.with_merge_mode(MergeMode::Append));
        Ok(content.into_iter().collect())
    }

    fn think(&mut self, block: u64, delta: &Value) -> Result<Option<Content>> {
        // The parts of one block have one id, so they become one content.
        let thought = self.thoughts.entry(block).or_insert_with(|| Thought {
            id: reasoning_id(),
            sealed: Vec::new(),
        });
        if let Some(sealed) = text(delta, "redactedContent") {
            let bytes = STANDARD.decode(sealed).map_err(|error| {
                unreadable("Bedrock sent redacted reasoning that is not base64.").with_source(error)
            })?;
            // Nobody can read a part of it, so it goes out one time at the end of its block.
            thought.sealed.extend(bytes);
            return Ok(None);
        }
        let (said, signature) = (text(delta, "text"), text(delta, "signature"));
        if said.is_none() && signature.is_none() {
            return Ok(None);
        }
        let body = ReasoningContent {
            id: Some(thought.id.clone()),
            // An empty text and not none: a signed block without a text must go back to the service too.
            text: Some(said.unwrap_or_default().to_owned()),
            protected_data: signature.map(str::to_owned),
            ..ReasoningContent::default()
        };
        Ok(Some(body.into()))
    }

    fn close(&mut self, block: u64) -> Option<Content> {
        let thought = self.thoughts.remove(&block)?;
        let is_sealed = !thought.sealed.is_empty();
        is_sealed.then(|| redacted_reasoning(thought.id, STANDARD.encode(thought.sealed)))
    }
}
