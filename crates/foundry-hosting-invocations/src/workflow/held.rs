//! The frames of one turn, with a limit.

use agent_framework_core::types::JsonMap;
use serde_json::Value;

const UPDATES: [&str; 2] = ["agent_response_update", "chat_response_update"];
/// An update with another field, for example the reason of the end, stays a frame of its own.
const PLAIN: [&str; 12] = [
    "type",
    "contents",
    "role",
    "author_name",
    "agent_id",
    "response_id",
    "message_id",
    "phase",
    "place",
    "model",
    "created_at",
    "additional_properties",
];
const CONTENTS: &str = "contents";
const PROPERTIES: &str = "additional_properties";

/// Keeps frames up to a limit in bytes. Text that only goes on with the message before it becomes a part of the same frame. So a long
/// answer is one frame, and not one for each word.
pub(super) struct Frames {
    limit: usize,
    size: usize,
    frames: Vec<Value>,
    /// The text of the last frame, when more text can come.
    text: Option<String>,
    is_over: bool,
}

impl Frames {
    pub(super) const fn new(limit: usize) -> Self {
        Self {
            limit,
            size: 0,
            frames: Vec::new(),
            text: None,
            is_over: false,
        }
    }

    /// Keeps a frame. After the limit nothing stays, and this and each later call give `false`.
    pub(super) fn add(&mut self, frame: &Value) -> bool {
        if self.is_over {
            return false;
        }
        let text = plain_text(frame);
        let goes_on = |last: &Value| goes_on(last, frame);
        let is_next =
            text.is_some() && self.text.is_some() && self.frames.last().is_some_and(goes_on);
        self.size = self.size.saturating_add(match text {
            // JSON writes each letter for itself, so the frame grows by the text without its quotes.
            Some(text) if is_next => size(&Value::from(text)).saturating_sub(2),
            _ => size(frame),
        });
        if self.size > self.limit {
            *self = Self {
                is_over: true,
                ..Self::new(self.limit)
            };
            return false;
        }
        match (text, &mut self.text) {
            (Some(new), Some(text)) if is_next => text.push_str(new),
            _ => {
                self.close_text();
                self.text = text.map(str::to_owned);
                self.frames.push(frame.clone());
            }
        }
        true
    }

    /// Writes the whole text into its frame.
    fn close_text(&mut self) {
        let Some(text) = self.text.take() else {
            return;
        };
        let last = self.frames.last_mut();
        let slot = last.and_then(|frame| frame.pointer_mut("/data/contents/0/text"));
        if let Some(slot) = slot {
            *slot = text.into();
        }
    }

    /// All frames, or nothing when they were more than the limit.
    pub(super) fn finish(mut self) -> Option<Vec<Value>> {
        self.close_text();
        (!self.is_over).then_some(self.frames)
    }
}

fn size(value: &Value) -> usize {
    value.to_string().len()
}

fn update(frame: &Value) -> Option<&JsonMap> {
    frame.get("data")?.as_object()
}

fn part(update: &JsonMap) -> Option<&JsonMap> {
    match update.get(CONTENTS)?.as_array()?.as_slice() {
        [part] => part.as_object(),
        _ => None,
    }
}

/// The text of a frame that only adds text to a message.
fn plain_text(frame: &Value) -> Option<&str> {
    let is_empty = |fields: &JsonMap| {
        let properties = fields.get(PROPERTIES);
        properties.is_none_or(|all| all.is_null() || all.as_object().is_some_and(JsonMap::is_empty))
    };
    let update =
        update(frame).filter(|_| frame.get("type").is_some_and(|kind| kind == "output"))?;
    let kind = update.get("type")?.as_str()?;
    let is_plain = UPDATES.contains(&kind)
        && update.keys().all(|name| PLAIN.contains(&name.as_str()))
        && is_empty(update);
    let part = part(update).filter(|_| is_plain)?;
    // For example an annotation changes what the text means.
    let names = ["type", "text", PROPERTIES];
    let is_text = part.get("type")? == "text"
        && part.keys().all(|name| names.contains(&name.as_str()))
        && is_empty(part);
    part.get("text")?.as_str().filter(|_| is_text)
}

/// True when both frames are text for one message of one executor.
fn goes_on(last: &Value, next: &Value) -> bool {
    let others = |update: &JsonMap| update.keys().filter(|name| *name != CONTENTS).count();
    let (Some(first), Some(second)) = (update(last), update(next)) else {
        return false;
    };
    last.get("executor_id") == next.get("executor_id")
        && others(first) == others(second)
        && first
            .iter()
            .all(|(name, value)| name == CONTENTS || second.get(name) == Some(value))
        && part(first).map(JsonMap::len) == part(second).map(JsonMap::len)
}
