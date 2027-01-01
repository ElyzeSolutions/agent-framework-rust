//! Answers that the service cuts into pieces.
//!
//! A long answer can stop with a token. The same request with the token gives the next piece. The caller sees one answer.

use std::collections::HashSet;

use agent_framework_core::types::Result;
use serde_json::{Map, Value};

use super::{candidate, invalid, text};

/// The most pieces after the first one. A service that always has a new token would keep the client busy without an end.
const MOST_PIECES: usize = 1000;

/// The tokens that the client followed for one answer.
#[derive(Default)]
pub(crate) struct Tokens(HashSet<String>);

impl Tokens {
    /// Remembers a token before the client follows it.
    ///
    /// # Errors
    ///
    /// The client followed this token before, so the same pieces would come again. Or the answer has too many pieces.
    pub(crate) fn follow(&mut self, token: &str) -> Result<()> {
        if self.0.contains(token) {
            return Err(invalid(
                "the next piece of the answer has the token of an earlier piece",
            ));
        }
        if self.0.len() >= MOST_PIECES {
            return Err(invalid("the answer has too many pieces"));
        }
        self.0.insert(token.to_owned());
        Ok(())
    }
}

/// The token of the next piece.
pub(super) fn token(answer: &Value) -> Option<&str> {
    candidate(answer).and_then(|candidate| text(candidate, "continuationToken"))
}

/// True when the answer goes on after this piece.
pub(super) fn goes_on(answer: &Value) -> bool {
    let reason = candidate(answer).and_then(|candidate| text(candidate, "finishReason"));
    matches!(reason, None | Some("CONTINUATION"))
}

/// Hides that a piece ended, because the answer did not.
pub(super) fn clear_finish(answer: &mut Value) {
    if let Some(Value::Object(candidate)) = answer.pointer_mut("/candidates/0") {
        candidate.remove("finishReason");
    }
}

/// Adds the counts of tokens of the pieces before.
pub(super) fn add_usage(answer: &mut Value, before: &Map<String, Value>) {
    if before.is_empty() {
        return;
    }
    let Some(answer) = answer.as_object_mut() else {
        return;
    };
    let usage = answer
        .entry("usageMetadata")
        .or_insert_with(|| Map::new().into());
    let Some(usage) = usage.as_object_mut() else {
        return;
    };
    for (name, count) in before {
        let Some(count) = count.as_u64() else {
            continue;
        };
        let known = usage.get(name).and_then(Value::as_u64).unwrap_or_default();
        usage.insert(name.clone(), known.saturating_add(count).into());
    }
}

pub(super) fn usage(answer: &Value) -> Map<String, Value> {
    let usage = answer.get("usageMetadata").and_then(Value::as_object);
    usage.cloned().unwrap_or_default()
}

/// What comes after a piece.
pub(crate) enum Next {
    /// The piece with this token.
    Piece(String),
    /// Nothing. This is the whole answer.
    Done(Value),
}

/// The pieces of a whole answer.
#[derive(Default)]
pub(crate) struct Whole {
    parts: Vec<Value>,
    usage: Map<String, Value>,
}

impl Whole {
    /// Adds a piece.
    pub(crate) fn add(&mut self, mut piece: Value, may_go_on: bool) -> Next {
        add_usage(&mut piece, &self.usage);
        if may_go_on
            && goes_on(&piece)
            && let Some(token) = token(&piece).map(str::to_owned)
        {
            self.usage = usage(&piece);
            append(&mut self.parts, take_parts(&mut piece));
            return Next::Piece(token);
        }
        if self.parts.is_empty() {
            return Next::Done(piece);
        }
        let mut parts = std::mem::take(&mut self.parts);
        append(&mut parts, take_parts(&mut piece));
        put_parts(&mut piece, parts.into());
        Next::Done(piece)
    }
}

/// Adds the parts of the next piece. The service can cut inside of a word, so the text on both sides of the cut becomes one part.
fn append(parts: &mut Vec<Value>, more: Vec<Value>) {
    let mut more = more.into_iter();
    if let Some(last) = parts.last_mut()
        && let Some(first) = more.next()
    {
        let thought = joinable(last).map(|(thought, _)| thought);
        match (joinable(&first), last.get_mut("text")) {
            (Some((next, after)), Some(Value::String(text))) if thought == Some(next) => {
                text.push_str(after);
            }
            _ => parts.push(first),
        }
    }
    parts.extend(more);
}

/// Whether this part is a thought, and its text. `None` when it has something else too.
fn joinable(part: &Value) -> Option<(bool, &str)> {
    let fields = part.as_object()?;
    let is_text = fields
        .keys()
        .all(|name| name == "text" || name == "thought");
    let thought = fields.get("thought").and_then(Value::as_bool);
    let text = fields.get("text")?.as_str().filter(|_| is_text)?;
    Some((thought.unwrap_or_default(), text))
}

fn take_parts(answer: &mut Value) -> Vec<Value> {
    match answer.pointer_mut("/candidates/0/content/parts") {
        Some(Value::Array(parts)) => std::mem::take(parts),
        _ => Vec::new(),
    }
}

/// The last piece can be blocked. It has no candidate then, but the pieces before it stay.
fn put_parts(answer: &mut Value, parts: Value) {
    let Some(fields) = answer.as_object_mut() else {
        return;
    };
    let candidates = fields.entry("candidates").or_insert(Value::Null);
    if candidates.get(0).is_none() {
        *candidates = serde_json::json!([{}]);
    }
    if let Some(Value::Object(candidate)) = candidates.get_mut(0) {
        let content = candidate.entry("content");
        let content = content.or_insert_with(|| serde_json::json!({"role": "model"}));
        if let Some(content) = content.as_object_mut() {
            content.insert("parts".to_owned(), parts);
        }
    }
}
