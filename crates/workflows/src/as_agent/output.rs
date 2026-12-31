//! Reads one output of a workflow as a part of a conversation.

use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, ContentKind, Message, Result, Role,
};
use serde_json::Value;

use crate::DataValue;

/// An output of an executor.
pub(super) enum Output {
    /// A part of a streamed answer.
    Update(AgentResponseUpdate),
    /// The answer of an agent.
    Response(AgentResponse),
    /// Messages.
    Messages(Vec<Message>),
    /// Anything else, with the output itself.
    Contents(Vec<Content>, DataValue),
}

impl Output {
    pub(super) fn read(data: &DataValue) -> Result<Self> {
        if let Some(update) = data.exact() {
            return Ok(Self::Update(update));
        }
        if let Some(response) = data.exact() {
            return Ok(Self::Response(response));
        }
        if let Some(message) = data.exact() {
            return Ok(Self::Messages(vec![message]));
        }
        if let Some(messages) = data.exact() {
            return Ok(Self::Messages(messages));
        }
        let mut contents = Vec::new();
        collect(data, &mut contents)?;
        Ok(Self::Contents(contents, data.clone()))
    }
}

fn collect(data: &DataValue, contents: &mut Vec<Content>) -> Result<()> {
    if let Some(content) = data.exact() {
        contents.push(content);
    } else if let Some(items) = data.items() {
        items.iter().try_for_each(|item| collect(item, contents))?;
    } else if let Some(list) = data.exact::<Vec<Content>>() {
        contents.extend(list);
    } else {
        collect_json(data.to_json()?, contents);
    }
    Ok(())
}

fn collect_json(value: Value, contents: &mut Vec<Content>) {
    match value {
        Value::Null => {}
        Value::String(text) => contents.push(Content::text(text)),
        Value::Array(items) => {
            for item in items {
                collect_json(item, contents);
            }
        }
        value => contents.push(Content::text(value.to_string())),
    }
}

/// True for a call or a decision that belongs to the inside of the workflow. Without its result, the caller could take it for a call
/// that somebody must run.
pub(super) fn is_internal(contents: &[Content]) -> bool {
    contents.iter().any(|content| match &content.kind {
        ContentKind::FunctionCall(call) => !call.informational_only,
        ContentKind::ApprovalResponse(_) => true,
        _ => false,
    })
}

/// The messages that are for the caller.
pub(super) fn visible(mut messages: Vec<Message>) -> Vec<Message> {
    messages.retain(|message| message.role == Role::ASSISTANT && !is_internal(&message.contents));
    messages
}
