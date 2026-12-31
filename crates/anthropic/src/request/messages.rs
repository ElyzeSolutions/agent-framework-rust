//! The messages of a conversation become the list `messages` of the request.

use agent_framework_core::transcript::Entry;
use agent_framework_core::types::{Content, ContentKind, Message, Result, Role, get_property};
use serde_json::{Value, json};

use super::item::kind;
use super::marks::Place;
use super::{calls, contents, marks, reasoning};
use crate::{BLOCK, NAMESPACE};

/// The messages in the form of the service.
pub(super) struct Written {
    pub(super) messages: Vec<Value>,
    /// The text of the first message, when it is one of the system. The service has a field of its own for it.
    pub(super) system: Option<String>,
    /// The ends of the parts that the prompt cache can keep.
    pub(super) cache_points: Vec<Place>,
}

pub(super) fn write(entries: &[Entry]) -> Result<Written> {
    let entries = entries.iter().filter(|entry| !entry.is_excluded());
    let mut entries = entries.peekable();
    let first = entries.next_if(|entry| entry.message.role == Role::SYSTEM);
    let mut written = Written {
        messages: Vec::new(),
        system: first.map(|entry| entry.message.text()),
        cache_points: Vec::new(),
    };
    for entry in entries {
        let before = written.messages.len();
        add_groups(&mut written.messages, &entry.message)?;
        if entry.marks.cache_point {
            let place = marks::last_place(&written.messages, before);
            written.cache_points.extend(place);
        }
    }
    // The service wants the last word from the user, also when one agent goes on with the answer of another one.
    if written.messages.last().is_some_and(ends_the_turn) {
        written
            .messages
            .push(json!({"role": "user", "content": "Continue"}));
    }
    Ok(written)
}

/// Adds a message. The service wants calls in messages of the assistant and results in messages of the user, so one message can
/// become several.
fn add_groups(out: &mut Vec<Value>, message: &Message) -> Result<()> {
    let default = if message.role == Role::ASSISTANT {
        "assistant"
    } else {
        "user"
    };
    let mut open: Option<(&str, Vec<Value>)> = None;
    for block in contents::blocks(message)? {
        let role = role_of(&block).unwrap_or(default);
        match &mut open {
            Some((known, blocks)) if *known == role => blocks.push(block),
            _ => out.extend(open.replace((role, vec![block])).map(group)),
        }
    }
    out.extend(open.map(group));
    Ok(())
}

fn group((role, content): (&str, Vec<Value>)) -> Value {
    json!({"role": role, "content": content})
}

fn role_of(block: &Value) -> Option<&'static str> {
    match kind(block) {
        "tool_use"
        | "mcp_tool_use"
        | "server_tool_use"
        | "web_fetch_tool_result"
        | "web_search_tool_result" => Some("assistant"),
        "tool_result" | "mcp_tool_result" => Some("user"),
        _ => None,
    }
}

/// True for a message of the assistant that waits for nothing.
fn ends_the_turn(message: &Value) -> bool {
    let is_assistant = message.get("role").and_then(Value::as_str) == Some("assistant");
    let blocks = message.get("content").and_then(Value::as_array);
    let is_call = |block| matches!(kind(block), "tool_use" | "mcp_tool_use" | "server_tool_use");
    is_assistant && !blocks.into_iter().flatten().any(is_call)
}

/// The messages of an answer that the service paused, so that it can go on. `None` when it would not see again all that it wrote.
pub(super) fn continuation(messages: &[Message], has_loss: bool) -> Option<Vec<Value>> {
    let mut left_out: Vec<&str> = messages
        .iter()
        .flat_map(|message| &message.contents)
        .filter(|content| !match &content.kind {
            ContentKind::Text(_) => true,
            ContentKind::Reasoning(body) => {
                !reasoning::is_redacted(content)
                    || body
                        .protected_data
                        .as_ref()
                        .is_some_and(|it| !it.is_empty())
            }
            ContentKind::Other(_) => {
                get_property(&content.additional_properties, NAMESPACE, BLOCK).is_some()
            }
            _ => calls::is_replayable(content),
        })
        .map(Content::type_name)
        .collect();
    left_out.extend(has_loss.then_some("unknown delta"));
    left_out.sort_unstable();
    left_out.dedup();
    let mut out = Vec::new();
    let written = messages
        .iter()
        .try_for_each(|message| add_groups(&mut out, message));
    if !left_out.is_empty() || written.is_err() {
        // Safe in a log: `join` gives names of types.
        tracing::warn!(
            "Anthropic pause_turn content cannot be replayed faithfully; returning the paused response. Unsupported content \
             types: {}",
            left_out.join(", ")
        );
        return None;
    }
    Some(out)
}
