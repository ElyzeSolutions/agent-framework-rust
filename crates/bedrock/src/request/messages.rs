//! Messages become the fields `system` and `messages`.
//!
//! The service wants the roles in turn, and it wants the results of all calls in the one message after the calls. So neighbors with
//! the same role become one message.

use agent_framework_core::transcript::Entry;
use agent_framework_core::types::{ContentKind, Message, Result, Role};
use serde_json::{Value, json};

use super::blocks;
use super::history::{self, Pending};
use crate::object;

/// How earlier calls of tools go out.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ToolHistory {
    /// As calls and results.
    Blocks,
    /// As text. The request has no tools, and the service refuses calls and results in it.
    Text,
}

/// The messages in the form of the service.
#[derive(Default)]
pub(super) struct Conversation {
    /// The texts of the system messages.
    pub(super) system: Vec<Value>,
    pub(super) messages: Vec<Value>,
    /// The names of the tools that the history has, each one time, in the order of their first call.
    pub(super) called: Vec<String>,
}

/// Writes the messages that the model sees.
pub(super) fn write(entries: &[Entry], history: ToolHistory) -> Result<Conversation> {
    let mut out = Conversation::default();
    let mut pending = Pending::default();
    let mut turns: Vec<Turn> = Vec::new();
    for entry in entries.iter().filter(|entry| !entry.is_excluded()) {
        let message = &entry.message;
        let is_system = message.role == Role::SYSTEM;
        let is_assistant = message.role == Role::ASSISTANT;
        let earlier_calls = pending.len();
        let mut blocks = if is_system {
            let text = message.text();
            (!text.is_empty())
                .then(|| json!({"text": text}))
                .into_iter()
                .collect()
        } else {
            let mut writer = Writer {
                message,
                history,
                pending: &mut pending,
                called: &mut out.called,
            };
            writer.write()?
        };
        if blocks.is_empty() {
            continue;
        }
        if entry.marks.cache_point {
            blocks.push(json!({"cachePoint": {"type": "default"}}));
        }
        if is_system {
            out.system.extend(blocks);
            continue;
        }
        match turns.last_mut() {
            Some(last) if last.is_assistant == is_assistant => last.blocks.extend(blocks),
            _ => {
                if is_assistant {
                    // The model went on, so a result for a call before it comes too late.
                    pending.forget(earlier_calls);
                }
                turns.push(Turn {
                    is_assistant,
                    blocks,
                });
            }
        }
    }
    out.messages = turns.into_iter().map(Turn::into_json).collect();
    Ok(out)
}

/// One message of the service.
struct Turn {
    is_assistant: bool,
    blocks: Vec<Value>,
}

impl Turn {
    fn into_json(self) -> Value {
        let role = if self.is_assistant {
            "assistant"
        } else {
            "user"
        };
        object([("role", role.into()), ("content", self.blocks.into())])
    }
}

struct Writer<'a> {
    message: &'a Message,
    history: ToolHistory,
    pending: &'a mut Pending,
    called: &'a mut Vec<String>,
}

impl Writer<'_> {
    fn write(&mut self) -> Result<Vec<Value>> {
        let role = &self.message.role;
        let is_assistant = *role == Role::ASSISTANT;
        let mut out = Vec::new();
        for content in &self.message.contents {
            let block = match &content.kind {
                ContentKind::FunctionCall(call) => {
                    if !self.called.contains(&call.name) {
                        self.called.push(call.name.clone());
                    }
                    let id = self.pending.open(call);
                    Some(match self.history {
                        ToolHistory::Blocks => history::call(call, &id),
                        ToolHistory::Text => history::call_text(call),
                    })
                }
                ContentKind::FunctionResult(result) => {
                    // The service refuses a result without its call.
                    let Some(known) = self.pending.close(&result.call_id) else {
                        tracing::debug!("a tool result has no open call and is left out");
                        continue;
                    };
                    Some(match self.history {
                        ToolHistory::Blocks => history::result(result, &known),
                        ToolHistory::Text => history::result_text(result, &known),
                    })
                }
                _ => blocks::write(content, role)?,
            };
            if let Some(block) = block {
                out.push(block);
            } else {
                tracing::debug!(
                    content = content.type_name(),
                    "a content has no form in Bedrock and is left out"
                );
            }
        }
        // Results after a new question belong to no call any more.
        if !out.is_empty() && !is_assistant && *role != Role::TOOL {
            self.pending.clear();
        }
        Ok(out)
    }
}
