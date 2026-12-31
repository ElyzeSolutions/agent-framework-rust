//! Joins the stored conversation and the one that the client sent.

use std::collections::{HashMap, HashSet};

use agent_framework_core::types::{JsonMap, Result};
use serde_json::Value;

use super::{call_id_of, calls_of};
use crate::json::first_text;
use crate::messages::{Sourced, protocol_role, rename, to_snapshot};

/// The history for the next run: all stored messages, and what is new in the messages of the client.
///
/// The client sends the whole conversation again, but only the stored one counts. New are only messages of the user, and
/// results for calls that the server asked for. `interrupts` are the open questions of the stored conversation.
///
/// # Errors
///
/// A medium in a message has a media type that is not a text.
pub fn extend_history(
    stored: Vec<JsonMap>,
    sent: Vec<JsonMap>,
    interrupts: &[JsonMap],
) -> Result<Vec<Sourced<JsonMap>>> {
    if stored.is_empty() {
        return Ok(sent.into_iter().map(Sourced::sent).collect());
    }
    if sent.is_empty() {
        return Ok(Vec::new());
    }
    let known = known_part(&stored, &sent)?;
    let start = if known > 0 {
        known
    } else {
        // Nothing fits, so only the newest question can be new.
        sent.iter()
            .rposition(|message| protocol_role(message.get("role")) == "user")
            .unwrap_or(0)
    };
    let mut asked = None;
    let new: Vec<_> = sent
        .into_iter()
        .skip(start)
        .filter(|message| {
            let is_allowed = match lower_role(message).as_str() {
                "user" => true,
                "tool" => call_id_of(message).is_some_and(|id| {
                    let asked = asked.get_or_insert_with(|| open_calls(&stored, interrupts));
                    asked.contains(&id)
                }),
                _ => false,
            };
            if !is_allowed {
                tracing::warn!(
                    "left out a message of the client; only questions of the user and results of open calls extend the \
                     stored conversation"
                );
            }
            is_allowed
        })
        .map(Sourced::sent)
        .collect();
    let stored = stored.into_iter().map(Sourced::stored);
    Ok(stored.chain(new).collect())
}

fn lower_role(message: &JsonMap) -> String {
    let role = message.get("role").and_then(Value::as_str);
    role.unwrap_or_default().to_lowercase()
}

/// The calls that wait for a result, and the open questions.
fn open_calls(stored: &[JsonMap], interrupts: &[JsonMap]) -> HashSet<String> {
    let mut open = HashSet::new();
    let mut answered = HashSet::new();
    for message in stored {
        open.extend(calls_of(message));
        if protocol_role(message.get("role")) == "tool" {
            answered.extend(call_id_of(message));
        }
    }
    open.retain(|id| !answered.contains(id));
    for interrupt in interrupts {
        open.extend(first_text(interrupt, &["id"]));
        open.extend(first_text(interrupt, &["toolCallId", "tool_call_id"]));
    }
    open
}

/// What a message is, in a form that is quick to compare.
struct Mark {
    id: Option<String>,
    is_assistant: bool,
    /// The number of the content. The same content has the same number.
    content: usize,
}

impl Mark {
    /// Is this message of the client the stored one?
    fn is_same(&self, sent: &Self) -> bool {
        if let (Some(stored), Some(sent)) = (&self.id, &sent.id) {
            if stored == sent {
                return true;
            }
            // A client can give a message of the assistant a new id, but not one of the user.
            if !self.is_assistant {
                return false;
            }
        }
        self.content == sent.content
    }
}

/// How many messages at the start of `sent` are new for nobody, for a request that adds to the stored conversation.
fn known_part(stored: &[JsonMap], sent: &[JsonMap]) -> Result<usize> {
    let known = known_messages(stored, sent)?;
    let last = sent
        .last()
        .filter(|last| protocol_role(last.get("role")) == "user");
    // The last message is a question without an id: the person asks the same again.
    let is_new =
        known == sent.len() && last.is_some_and(|last| first_text(last, &["id"]).is_none());
    Ok(if is_new { known - 1 } else { known })
}

/// How many messages at the start of `sent` are stored already.
pub(crate) fn known_messages(stored: &[JsonMap], sent: &[JsonMap]) -> Result<usize> {
    let mut contents = HashMap::new();
    let mut mark = |message: &JsonMap| -> Result<Mark> {
        let content = content_of(message.clone())?;
        let next = contents.len();
        Ok(Mark {
            id: first_text(message, &["id"]),
            is_assistant: protocol_role(message.get("role")) == "assistant",
            content: *contents.entry(content).or_insert(next),
        })
    };
    let stored: Vec<Mark> = stored.iter().map(&mut mark).collect::<Result<_>>()?;
    let sent: Vec<Mark> = sent.iter().map(&mut mark).collect::<Result<_>>()?;
    let Some(first) = sent.first() else {
        return Ok(0);
    };
    let mut best = 0;
    for start in 0..stored.len() {
        let rest = stored.get(start..).unwrap_or_default();
        // A place that cannot be better costs nothing.
        if rest.len() <= best {
            break;
        }
        let same = rest
            .iter()
            .zip(&sent)
            .take_while(|(stored, sent)| stored.is_same(sent))
            .count();
        let has_same_id = rest
            .first()
            .is_some_and(|stored| stored.id.is_some() && stored.id == first.id);
        // One equal text alone says little: a person can write "yes" two times.
        if same >= 2 || (same == 1 && has_same_id) {
            best = best.max(same);
        }
    }
    Ok(best)
}

/// The content of a message without its id, with one name for each field.
fn content_of(message: JsonMap) -> Result<String> {
    let mut message = to_snapshot(message)?;
    message.remove("id");
    rename(&mut message, "toolCalls", "tool_calls");
    rename(&mut message, "toolCallId", "tool_call_id");
    rename(&mut message, "encryptedValue", "encrypted_value");
    // `Value` sorts its fields, or keeps their order; so sort here.
    let sorted: std::collections::BTreeMap<_, _> = message.into_iter().collect();
    Ok(serde_json::to_string(&sorted).unwrap_or_default())
}
