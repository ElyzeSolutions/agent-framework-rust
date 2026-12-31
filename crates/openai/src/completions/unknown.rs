//! Calls of a tool that is no function, for example of the kind `custom`.
//!
//! The framework cannot run them, but the program can. So each one is a content of an unknown type, and the next request sends it back.

use agent_framework_core::types::{Content, JsonMap, OtherContent, get_property};
use serde_json::{Value, json};

use crate::response::items::unknown_name;
use crate::response::json::Fields;

/// The call is in the property `openai.tool_call`, because its own fields could have a special meaning in a content.
const PROPERTY: &str = "tool_call";

/// A call that the framework does not know. None for a call of a function, also when it is not complete.
pub(super) fn content(call: &Value) -> Option<Content> {
    if !is_unknown(call) {
        return None;
    }
    let kind = call.kind();
    tracing::debug!(kind, "a call of a tool of an unknown kind");
    let content = Content::from(OtherContent {
        type_name: unknown_name(kind),
        ..OtherContent::default()
    });
    Some(content.with_property("openai", json!({PROPERTY: call})))
}

/// The call as the service sent it.
pub(super) fn saved(content: &Content) -> Option<&JsonMap> {
    get_property(&content.additional_properties, "openai", PROPERTY)?.as_object()
}

fn is_unknown(call: &Value) -> bool {
    call.field("function").is_none() && !matches!(call.kind(), "" | "function")
}

/// The calls of a stream that are not complete yet, in the order in which they began.
#[derive(Default)]
pub(super) struct UnknownCalls(Vec<Pieces>);

struct Pieces {
    choice: i64,
    index: Option<i64>,
    call: Value,
}

impl UnknownCalls {
    /// Adds the calls in one piece of a choice.
    pub(super) fn add(&mut self, choice: i64, delta: &Value) {
        for piece in delta.list("tool_calls") {
            if piece.field("function").is_some() {
                continue;
            }
            let index = piece.number("index");
            let known = self.0.iter_mut().rev();
            let mut known = known.filter(|it| it.choice == choice && it.index == index);
            // Some services give each call the number 0. Another id says that a new call starts.
            let known = known.next().filter(|known| {
                let ids = known.call.filled("id").zip(piece.filled("id"));
                ids.is_none_or(|(known, id)| known == id)
            });
            if let Some(known) = known {
                append(&mut known.call, piece);
            } else if is_unknown(piece) {
                let mut call = piece.clone();
                // Only a piece has a number.
                if let Some(call) = call.as_object_mut() {
                    call.remove("index");
                }
                self.0.push(Pieces {
                    choice,
                    index,
                    call,
                });
            }
        }
    }

    /// The complete calls of a choice that ended.
    pub(super) fn take(&mut self, choice: i64) -> Vec<Content> {
        let calls = self.0.extract_if(.., |it| it.choice == choice);
        calls.filter_map(|it| content(&it.call)).collect()
    }

    /// The calls of the choices that never said their end.
    pub(super) fn take_all(&mut self) -> Vec<Content> {
        let calls = self.0.drain(..);
        calls.filter_map(|it| content(&it.call)).collect()
    }
}

/// Adds the next piece of a call. Texts become longer. What names the call or its tool comes complete, and some services repeat it.
fn append(known: &mut Value, piece: &Value) {
    let (Some(known), Some(piece)) = (known.as_object_mut(), piece.as_object()) else {
        return;
    };
    for (key, value) in piece {
        match (known.get_mut(key), value) {
            _ if key == "index" || value.is_null() => {}
            (Some(Value::String(known)), Value::String(more)) => {
                if known.is_empty() || !matches!(key.as_str(), "id" | "type" | "name") {
                    known.push_str(more);
                }
            }
            (Some(known @ Value::Object(_)), Value::Object(_)) => append(known, value),
            _ => {
                known.insert(key.clone(), value.clone());
            }
        }
    }
}
