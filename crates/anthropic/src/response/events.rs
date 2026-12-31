//! Reads the events of one answer.

use std::collections::HashMap;

use agent_framework_core::types::{
    Arguments, ChatResponse, ChatResponseUpdate, Content, ContentKind, FinishReason, FunctionCall,
    MergeMode, Raw, ReasoningContent, Result, Role, TextPlace,
};
use serde_json::Value;

use super::blocks::{self, merge_mode, raw};
use super::errors::{Interrupted, ServiceError, failed, invalidated};
use super::json::{Fields, RawJson};
use super::usage::Running;
use super::whole::is_local_call;
use super::{AnswerContext, citations};

/// What is known about the answer while its events come.
pub(super) struct Events {
    context: AnswerContext,
    /// The blocks that did not end yet, by their number.
    open: HashMap<i64, Open>,
    /// The block that started last. A delta without a number belongs to it.
    last: i64,
    usage: Running,
    /// The complete input of each call of an MCP tool.
    mcp_inputs: HashMap<String, String>,
    pub(super) stop_reason: Option<String>,
    /// The answer has a call for a tool of this program.
    pub(super) has_local_call: bool,
    pub(super) has_ended: bool,
    /// The service sent something for a block that has no place in it.
    pub(super) has_loss: bool,
    pub(super) seen: Interrupted,
}

/// A block between its start and its end.
enum Open {
    Text,
    /// A call whose input goes out in pieces.
    Call {
        id: String,
        is_local: bool,
    },
    /// A call of the code sandbox. Its code is one text, so it goes out at the end.
    Code {
        id: String,
        input: String,
    },
    Mcp {
        id: String,
        input: String,
    },
    /// A block without a type in the framework. It goes out when it is complete.
    Unknown {
        block: Value,
        input: String,
    },
    Other,
}

impl Events {
    pub(super) fn new(context: AnswerContext) -> Self {
        Self {
            context,
            open: HashMap::new(),
            last: 0,
            usage: Running::default(),
            mcp_inputs: HashMap::new(),
            stop_reason: None,
            has_local_call: false,
            has_ended: false,
            has_loss: false,
            seen: Interrupted::default(),
        }
    }

    /// Reads one event with this name. Many events have nothing for the reader.
    pub(super) fn read(&mut self, json: RawJson, name: &str) -> Result<Option<ChatResponseUpdate>> {
        let mut event = json.parse()?;
        self.seen.events += 1;
        let kind = event.filled("type").unwrap_or(name).to_owned();
        let update = match kind.as_str() {
            "message_start" => Some(self.start(&mut event)),
            "content_block_start" => {
                let block = event.get_mut("content_block").map(Value::take);
                let number = self.number(&event);
                let content = self.start_block(number, block.unwrap_or_default());
                content.map(|content| self.part(number, content))
            }
            "content_block_delta" => {
                let delta = event.get_mut("delta").map_or_default(Value::take);
                let number = self.number(&event);
                let content = self.delta(number, delta);
                content.map(|content| self.part(number, content))
            }
            "content_block_stop" => {
                let number = self.number(&event);
                let place = self.text_place(number).map(TextPlace::done);
                let content = self.end_block(number);
                (content.is_some() || place.is_some()).then(|| ChatResponseUpdate {
                    place,
                    ..ChatResponseUpdate::new(content.into_iter().collect())
                })
            }
            "message_delta" => Some(self.end_message(&event)),
            "message_stop" => {
                self.has_ended = true;
                let is_open = |open: &Open| matches!(open, Open::Call { is_local: true, .. });
                let is_cut = self.open.values().any(is_open);
                if self.has_local_call
                    && (is_cut || self.stop_reason.as_deref() != Some("tool_use"))
                {
                    return Err(invalidated());
                }
                None
            }
            "error" => {
                return Err(failed(ServiceError {
                    headers: self.context.headers.clone(),
                    ..ServiceError::read(&event)
                }));
            }
            "ping" => None,
            kind => {
                tracing::debug!(kind, "an event of an unknown type");
                None
            }
        };
        Ok(update.map(|update| ChatResponseUpdate {
            raw: Raw::new(json),
            ..update
        }))
    }

    fn number(&self, event: &Value) -> i64 {
        event.number("index").unwrap_or(self.last)
    }

    fn part(&self, number: i64, content: Content) -> ChatResponseUpdate {
        ChatResponseUpdate {
            place: self.text_place(number),
            ..ChatResponseUpdate::new(vec![content])
        }
    }

    /// Where the letters of an open text belong. Other blocks have no such place.
    fn text_place(&self, number: i64) -> Option<TextPlace> {
        let is_text = matches!(self.open.get(&number), Some(Open::Text));
        let part = u32::try_from(number).ok().filter(|_| is_text)?;
        Some(TextPlace::new(self.seen.response_id.clone()?, part))
    }

    fn start(&mut self, event: &mut Value) -> ChatResponseUpdate {
        let mut message = event.get_mut("message").map_or_default(Value::take);
        let blocks = match message.get_mut("content").map(Value::take) {
            Some(Value::Array(blocks)) => blocks,
            _ => Vec::new(),
        };
        let blocks = blocks.into_iter().map(|block| self.content(block));
        let mut contents: Vec<_> = blocks.collect();
        self.has_local_call |= contents.iter().any(is_local_call);
        contents.extend(self.usage_content(message.field("usage")));
        self.seen.response_id = message.name("id");
        self.note_reason(&message);
        ChatResponseUpdate {
            role: Some(Role::ASSISTANT),
            response_id: message.name("id"),
            message_id: message.name("id"),
            model: message.name("model"),
            finish_reason: finish_reason(&message),
            ..ChatResponseUpdate::new(contents)
        }
    }

    fn content(&self, block: Value) -> Content {
        let mut content = blocks::whole(block, self.context.local_shell.as_deref());
        content.merge_mode = merge_mode(&content);
        content
    }

    fn start_block(&mut self, number: i64, block: Value) -> Option<Content> {
        self.last = number;
        let content = self.content(block);
        let input = String::new();
        let (open, content) = match &content.kind {
            ContentKind::Other(_) => {
                let block = content.raw.get::<Value>().cloned().unwrap_or_default();
                (Open::Unknown { block, input }, None)
            }
            ContentKind::FunctionCall(call) => {
                let is_local = !call.informational_only;
                self.has_local_call |= is_local;
                let id = call.call_id.clone();
                (Open::Call { id, is_local }, Some(content))
            }
            ContentKind::CodeInterpreterCall(call) => {
                let id = call.call_id.clone().unwrap_or_default();
                (Open::Code { id, input }, Some(content))
            }
            ContentKind::McpCall(call) => {
                let id = call.call_id.clone();
                (Open::Mcp { id, input }, Some(content))
            }
            ContentKind::Text(_) => (Open::Text, Some(content)),
            _ => (Open::Other, Some(content)),
        };
        self.open.insert(number, open);
        content
    }

    fn delta(&mut self, number: i64, delta: Value) -> Option<Content> {
        let open = self.open.get_mut(&number);
        if let Some(Open::Unknown { block, input }) = open {
            add_to_block(block, input, delta);
            return None;
        }
        let thought = |text: Option<String>, protected_data: Option<String>| {
            Content::from(ReasoningContent {
                text,
                protected_data,
                ..ReasoningContent::default()
            })
        };
        let mut content = match delta.kind() {
            "text_delta" => Content::text(delta.text("text").unwrap_or_default()),
            "citations_delta" => blocks::noted("", citations::of(&delta)),
            "thinking_delta" => {
                let text = delta.text("thinking").unwrap_or_default();
                thought(Some(text.to_owned()), None)
            }
            "signature_delta" => thought(None, delta.name("signature")),
            "input_json_delta" => {
                let part = delta.text("partial_json").unwrap_or_default();
                match open {
                    Some(Open::Call { id, is_local }) => Content::from(FunctionCall {
                        call_id: id.clone(),
                        arguments: Some(Arguments::Text(part.to_owned())),
                        informational_only: !*is_local,
                        hosted: !*is_local,
                        ..FunctionCall::default()
                    }),
                    Some(Open::Code { input, .. } | Open::Mcp { input, .. }) => {
                        input.push_str(part);
                        return None;
                    }
                    _ => return None,
                }
            }
            kind => {
                tracing::debug!(kind, "a part of an unknown type");
                self.has_loss = true;
                return None;
            }
        };
        content.merge_mode = Some(MergeMode::Append);
        content.raw = raw(delta);
        Some(content)
    }

    fn end_block(&mut self, number: i64) -> Option<Content> {
        match self.open.remove(&number)? {
            Open::Code { id, input } if !input.is_empty() => {
                let read = serde_json::from_str(&input);
                let input = read.unwrap_or(Value::String(input));
                let mut content = blocks::code_call(id, Some(&input));
                // The start had an empty input in this place.
                content.merge_mode = Some(MergeMode::Replace);
                Some(content)
            }
            Open::Mcp { id, input } if !input.is_empty() => {
                self.mcp_inputs.insert(id, input);
                None
            }
            Open::Unknown { mut block, input } => {
                if let (Ok(input), Some(fields)) =
                    (serde_json::from_str::<Value>(&input), block.as_object_mut())
                {
                    fields.insert("input".to_owned(), input);
                }
                Some(blocks::unknown(block))
            }
            _ => None,
        }
    }

    fn end_message(&mut self, event: &Value) -> ChatResponseUpdate {
        let delta = event.field("delta").unwrap_or(&Value::Null);
        self.note_reason(delta);
        let usage = self.usage_content(event.field("usage"));
        ChatResponseUpdate {
            finish_reason: finish_reason(delta),
            ..ChatResponseUpdate::new(usage.into_iter().collect())
        }
    }

    fn note_reason(&mut self, holder: &Value) {
        let reason = holder.name("stop_reason");
        self.stop_reason = reason.or(self.stop_reason.take());
    }

    fn usage_content(&mut self, usage: Option<&Value>) -> Option<Content> {
        let usage = usage?;
        let mut content = Content::usage(self.usage.step(usage)?);
        content.merge_mode = Some(MergeMode::Append);
        content.raw = raw(usage.clone());
        Some(content)
    }

    /// Gives each call of an MCP tool its input. The updates cannot have it: the framework cannot join two parts of such a call.
    pub(super) fn complete(&mut self, response: &mut ChatResponse) {
        let messages = response.messages.iter_mut();
        for content in messages.flat_map(|message| &mut message.contents) {
            if let ContentKind::McpCall(call) = &mut content.kind
                && let Some(input) = self.mcp_inputs.remove(&call.call_id)
            {
                call.arguments = Some(Arguments::Text(input));
            }
        }
    }
}

/// Adds a part to a block of an unknown type. Texts grow, and any other value takes the place of the old one.
fn add_to_block(block: &mut Value, input: &mut String, delta: Value) {
    let (Value::Object(fields), Value::Object(delta)) = (block, delta) else {
        return;
    };
    for (key, value) in delta {
        match (key.as_str(), value) {
            ("type", _) | (_, Value::Null) => {}
            ("partial_json", Value::String(part)) => input.push_str(&part),
            (_, Value::String(part)) => match fields.get_mut(&key) {
                Some(Value::String(text)) => text.push_str(&part),
                _ => {
                    fields.insert(key, part.into());
                }
            },
            (_, value) => {
                fields.insert(key, value);
            }
        }
    }
}

/// Why the answer ended, in the words of the framework. A reason that only this service has stays as it is.
pub(super) fn finish_reason(holder: &Value) -> Option<FinishReason> {
    Some(match holder.filled("stop_reason")? {
        "stop_sequence" | "end_turn" => FinishReason::STOP,
        "max_tokens" => FinishReason::LENGTH,
        "tool_use" => FinishReason::TOOL_CALLS,
        "refusal" => FinishReason::CONTENT_FILTER,
        other => FinishReason::from(other.to_owned()),
    })
}
