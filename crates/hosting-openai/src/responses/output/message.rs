//! Texts, refusals and media: the parts of a message.

use std::collections::HashSet;

use agent_framework_core::types::{Content, Error, ErrorKind, MergeMode, Result};
use serde_json::{Value, json};

use super::Writer;
use crate::annotations::citations;

pub(super) struct OpenMessage {
    index: usize,
    id: String,
    parts: Vec<Value>,
    part: Option<OpenPart>,
}

struct OpenPart {
    is_refusal: bool,
    text: String,
    notes: Vec<Value>,
    known_notes: HashSet<String>,
}

impl OpenPart {
    fn json(self, is_full: bool) -> Value {
        if self.is_refusal {
            return json!({"type": "refusal", "refusal": self.text});
        }
        let mut json = json!({"type": "output_text", "text": self.text, "annotations": self.notes});
        if let Some(fields) = json.as_object_mut().filter(|_| is_full) {
            fields.insert("logprobs".to_owned(), json!([]));
        }
        json
    }
}

/// What tells the place of a part in its events.
fn place(message: &OpenMessage) -> [(&'static str, Value); 3] {
    [
        ("item_id", json!(message.id)),
        ("output_index", json!(message.index)),
        ("content_index", json!(message.parts.len())),
    ]
}

impl Writer {
    pub(super) fn text(&mut self, content: &Content, text: &str) -> Result<()> {
        let is_refusal = content.is_refusal();
        let is_snapshot = content.merge_mode == Some(MergeMode::Replace) && !self.whole;
        if text.is_empty() && !self.whole && !is_snapshot {
            if content.annotations.as_ref().is_none_or(Vec::is_empty) {
                return Ok(());
            }
            // A citation can come after its text. It belongs to the part that is open.
            if let Some(OpenMessage {
                part: Some(part), ..
            }) = &self.message
                && !part.is_refusal
            {
                self.notes(content);
                return Ok(());
            }
        }
        let message = self.open_message()?;
        let is_same = message
            .part
            .as_ref()
            .is_some_and(|part| part.is_refusal == is_refusal);
        if !is_same || self.whole {
            self.close_part();
            self.open_part(is_refusal);
        }
        self.write(text, is_snapshot)?;
        self.notes(content);
        Ok(())
    }

    /// A text that joins no other text.
    pub(super) fn own_part(&mut self, text: &str) -> Result<()> {
        self.open_message()?;
        self.close_part();
        self.open_part(false);
        self.write(text, false)?;
        self.close_part();
        Ok(())
    }

    /// A picture, a sound or a file. It is complete at once.
    pub(super) fn media(&mut self, part: Value) -> Result<()> {
        self.open_message()?;
        self.close_part();
        let Self {
            message: Some(message),
            events,
            ..
        } = self
        else {
            return Ok(());
        };
        for name in ["response.content_part.added", "response.content_part.done"] {
            events.push(name, || {
                let [id, output, content] = place(message);
                [id, output, content, ("part", part.clone())]
            });
        }
        message.parts.push(part);
        Ok(())
    }

    fn open_message(&mut self) -> Result<&mut OpenMessage> {
        if self.message.is_none() {
            self.make_room();
            let id = self.next_message_id()?;
            let index = self.begin(json!({
                "id": id, "type": "message", "role": "assistant", "status": "in_progress", "content": [],
            }));
            self.message = Some(OpenMessage {
                index,
                id,
                parts: Vec::new(),
                part: None,
            });
        }
        let lost = || Error::new(ErrorKind::Agent, "the message is not open");
        self.message.as_mut().ok_or_else(lost)
    }

    fn open_part(&mut self, is_refusal: bool) {
        let is_full = self.full;
        let Some(message) = &mut self.message else {
            return;
        };
        let empty = || OpenPart {
            is_refusal,
            text: String::new(),
            notes: Vec::new(),
            known_notes: HashSet::new(),
        };
        self.events.push("response.content_part.added", || {
            let [id, output, content] = place(message);
            [id, output, content, ("part", empty().json(is_full))]
        });
        message.part = Some(empty());
    }

    /// Adds a text to the open part. A snapshot is the whole text up to now; the events can only add, so it must begin with the text
    /// that the reader has.
    fn write(&mut self, text: &str, is_snapshot: bool) -> Result<()> {
        let Some(message) = &mut self.message else {
            return Ok(());
        };
        let place = place(message);
        let Some(part) = &mut message.part else {
            return Ok(());
        };
        let delta = if is_snapshot {
            text.strip_prefix(part.text.as_str()).ok_or_else(|| {
                let text = "Cannot project a divergent replacement text snapshot onto an append-only Responses stream.";
                Error::new(ErrorKind::AgentInvalidResponse, text)
            })?
        } else {
            text
        };
        if delta.is_empty() {
            return Ok(());
        }
        part.text.push_str(delta);
        let [id, output, content] = place;
        if part.is_refusal {
            self.events.push("response.refusal.delta", || {
                [id, output, content, ("delta", json!(delta))]
            });
        } else {
            self.events.push("response.output_text.delta", || {
                [
                    id,
                    output,
                    content,
                    ("delta", json!(delta)),
                    ("logprobs", json!([])),
                ]
            });
        }
        Ok(())
    }

    /// Adds the citations of a content to the open part. A service can send the same one more than once.
    fn notes(&mut self, content: &Content) {
        let Some(message) = &mut self.message else {
            return;
        };
        let place = place(message);
        let Some(part) = message.part.as_mut().filter(|part| !part.is_refusal) else {
            return;
        };
        for note in citations(content.annotations.as_deref()) {
            if !part.known_notes.insert(note.to_string()) {
                continue;
            }
            let number = part.notes.len();
            self.events
                .push("response.output_text.annotation.added", || {
                    let [id, output, content] = place.clone();
                    [
                        id,
                        output,
                        content,
                        ("annotation_index", json!(number)),
                        ("annotation", note.clone()),
                    ]
                });
            part.notes.push(note);
        }
    }

    pub(super) fn close_part(&mut self) {
        let is_full = self.full;
        let Some(message) = &mut self.message else {
            return;
        };
        let Some(part) = message.part.take() else {
            return;
        };
        let is_refusal = part.is_refusal;
        let json = part.json(is_full);
        let text = |key: &str| json.get(key).cloned().unwrap_or_default();
        let [id, output, content] = place(message);
        if is_refusal {
            self.events.push("response.refusal.done", || {
                [id, output, content, ("refusal", text("refusal"))]
            });
        } else {
            self.events.push("response.output_text.done", || {
                [
                    id,
                    output,
                    content,
                    ("text", text("text")),
                    ("logprobs", json!([])),
                ]
            });
        }
        self.events.push("response.content_part.done", || {
            let [id, output, content] = place(message);
            [id, output, content, ("part", json.clone())]
        });
        message.parts.push(json);
    }

    pub(super) fn close_message(&mut self) {
        self.close_part();
        let Some(message) = self.message.take() else {
            return;
        };
        let item = json!({
            "id": message.id,
            "type": "message",
            "role": "assistant",
            "status": message_status(&self.closing),
            "content": message.parts,
        });
        self.finish(message.index, item);
    }
}

/// The status of an item that knows no failure.
pub(super) fn message_status(status: &str) -> &str {
    match status {
        "in_progress" | "completed" => status,
        _ => "incomplete",
    }
}
