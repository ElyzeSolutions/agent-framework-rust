//! What was said, as messages of the conventions.

use agent_framework_core::types::{Content, Role};
use agent_framework_media::realtime::{ClientAction, RealtimeItem};
use serde_json::{Value, json};

use crate::content::part;

/// A message with these parts.
pub(super) fn message(role: Option<&str>, parts: &[Value]) -> Value {
    json!({"role": role, "parts": parts})
}

/// A message with one part.
pub(super) fn short(role: &str, kind: &str, content: &str) -> Value {
    message(Some(role), &[json!({"type": kind, "content": content})])
}

/// What the program says. A change of the options and an event in the form of the service have no words.
pub(super) fn sent(action: &ClientAction) -> Option<Value> {
    match action {
        ClientAction::AddItem { item, .. } => {
            let parts: Vec<Value> = item.contents.iter().map(part).collect();
            (!parts.is_empty()).then(|| message(role(item), &parts))
        }
        ClientAction::Respond(options) => {
            let instructions = options.instructions.as_deref();
            let instructions = instructions.filter(|text| !text.is_empty());
            let instructions =
                instructions.map(|text| json!({"type": "instructions", "content": text}));
            let items = options.items.iter().flatten();
            let items = items.flat_map(|item| &item.contents).map(part);
            let parts: Vec<Value> = instructions.into_iter().chain(items).collect();
            (!parts.is_empty()).then(|| message(Some("user"), &parts))
        }
        ClientAction::AppendAudio(audio) => Some(message(Some("user"), &[part(audio)])),
        ClientAction::CommitAudio => {
            Some(message(Some("user"), &[json!({"type": "audio_commit"})]))
        }
        _ => None,
    }
}

/// An item of the model, with the contents that have no message yet.
pub(super) fn item(item: &RealtimeItem, mut is_new: impl FnMut(&Content) -> bool) -> Option<Value> {
    let new = item.contents.iter().filter(|content| is_new(content));
    let parts: Vec<Value> = new.map(part).collect();
    (!parts.is_empty()).then(|| message(role(item), &parts))
}

fn role(item: &RealtimeItem) -> Option<&str> {
    item.role.as_ref().map(Role::as_str)
}
