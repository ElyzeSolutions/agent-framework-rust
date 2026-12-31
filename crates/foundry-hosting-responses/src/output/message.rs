//! The text of the agent.

use agent_framework_core::types::Content;
use serde_json::{Value, json};

use super::{Open, Output, cite, fields, join, own, own_text};
use crate::failure::Result;

/// A message that can still get text.
#[derive(Debug)]
pub(super) struct OpenMessage {
    index: usize,
    id: String,
    /// The item at the provider, when its parts have numbers. Then all parts can get text until the end.
    provider_id: Option<String>,
    parts: Vec<Part>,
}

#[derive(Debug, Default)]
struct Part {
    number: Option<i64>,
    is_refusal: bool,
    text: String,
    notes: Vec<Value>,
    cites_pages: bool,
    is_done: bool,
}

impl Part {
    fn to_json(&self) -> Value {
        if self.is_refusal {
            json!({"type": "refusal", "refusal": self.text})
        } else {
            json!({"type": "output_text", "text": self.text, "annotations": self.notes, "logprobs": []})
        }
    }

    fn add_notes(&mut self, notes: Vec<Value>) {
        for note in notes {
            if !self.notes.contains(&note) {
                self.notes.push(note);
            }
        }
    }
}

impl OpenMessage {
    /// The pages of the tools belong to the end of this part.
    pub(super) fn cite_pages(&mut self, number: Option<i64>) {
        let has_numbers = self.provider_id.is_some();
        let part = match number.filter(|_| has_numbers) {
            Some(number) => {
                let mut parts = self.parts.iter_mut();
                parts.find(|part| part.number == Some(number))
            }
            None => self.parts.last_mut(),
        };
        if let Some(part) = part {
            part.cites_pages = true;
        }
    }

    fn place(&self, part: usize) -> [(&'static str, Value); 3] {
        [
            ("item_id", json!(self.id)),
            ("output_index", json!(self.index)),
            ("content_index", json!(part)),
        ]
    }

    fn to_item(&self, status: &str) -> [(&'static str, Value); 5] {
        let content: Vec<_> = self.parts.iter().map(Part::to_json).collect();
        [
            ("type", json!("message")),
            ("id", json!(self.id)),
            ("role", json!("assistant")),
            ("content", Value::Array(content)),
            ("status", json!(status)),
        ]
    }
}

impl Output {
    pub(super) fn text(
        &mut self,
        content: &Content,
        text: &str,
        message_id: Option<&str>,
        is_whole: bool,
    ) -> Result<()> {
        let number = own(content, "content_index", None).and_then(Value::as_i64);
        let provider_id = own_text(content, "item_id", None);
        let is_other =
            matches!((&self.message_id, message_id), (Some(old), Some(new)) if old != new);
        if let (false, Some(number), Some(provider_id)) = (is_whole, number, provider_id) {
            let message = self.numbered_message(provider_id, is_other);
            if let Some(id) = message_id {
                self.message_id = Some(id.to_owned());
            }
            return self.write_numbered(message, number, content, text);
        }
        let mut message = match self.open.take() {
            Some(Open::Message(message)) if message.provider_id.is_none() && !is_other => message,
            other => {
                self.open = other;
                self.close(false);
                self.begin_message(None)
            }
        };
        let is_refusal = content.is_refusal();
        let goes_on = |part: &Part| !is_whole && !part.is_done && part.is_refusal == is_refusal;
        if !message.parts.last().is_some_and(goes_on) {
            self.end_part(&mut message, None, false);
            self.begin_part(&mut message, None, is_refusal);
        }
        self.message_id = message_id.map(str::to_owned);
        let last = message.parts.len().saturating_sub(1);
        let written = self.write(&mut message, last, content, text);
        self.open = Some(Open::Message(message));
        written
    }

    fn begin_message(&mut self, provider_id: Option<&str>) -> OpenMessage {
        let mut message = OpenMessage {
            index: 0,
            id: self.answer.new_id("msg"),
            provider_id: provider_id.map(str::to_owned),
            parts: Vec::new(),
        };
        let item = fields(message.to_item("in_progress"));
        message.index = self.answer.begin(item);
        message
    }

    fn numbered_message(&mut self, provider_id: &str, is_other: bool) -> OpenMessage {
        match self.open.take() {
            Some(Open::Message(message))
                if message.provider_id.as_deref() == Some(provider_id) && !is_other =>
            {
                message
            }
            other => {
                self.open = other;
                self.close(false);
                self.begin_message(Some(provider_id))
            }
        }
    }

    fn write_numbered(
        &mut self,
        mut message: OpenMessage,
        number: i64,
        content: &Content,
        text: &str,
    ) -> Result<()> {
        let mut parts = message.parts.iter();
        let at = parts.position(|part| part.number == Some(number));
        let at = at.unwrap_or_else(|| {
            self.begin_part(&mut message, Some(number), content.is_refusal());
            message.parts.len() - 1
        });
        let written = self.write(&mut message, at, content, text);
        self.open = Some(Open::Message(message));
        written
    }

    fn begin_part(&mut self, message: &mut OpenMessage, number: Option<i64>, is_refusal: bool) {
        let part = Part {
            number,
            is_refusal,
            ..Part::default()
        };
        let [item, output, content] = message.place(message.parts.len());
        self.answer.event("response.content_part.added", || {
            [item, output, content, ("part", part.to_json())]
        });
        message.parts.push(part);
    }

    fn write(
        &mut self,
        message: &mut OpenMessage,
        at: usize,
        content: &Content,
        text: &str,
    ) -> Result<()> {
        let [item, output, index] = message.place(at);
        let Some(part) = message.parts.get_mut(at) else {
            return Ok(());
        };
        let new = join(&mut part.text, text, content.merge_mode)?;
        if !part.is_refusal {
            part.add_notes(cite::annotations(content.annotations.as_deref()));
        }
        if new.is_empty() {
            return Ok(());
        }
        let delta = ("delta", Value::String(new));
        if part.is_refusal {
            self.answer
                .event("response.refusal.delta", || [item, output, index, delta]);
        } else {
            self.answer.event("response.output_text.delta", || {
                [item, output, index, delta, ("logprobs", json!([]))]
            });
        }
        Ok(())
    }

    /// Ends a part, or the last one when no place is given.
    fn end_part(&mut self, message: &mut OpenMessage, at: Option<usize>, is_last: bool) {
        let at = at.unwrap_or_else(|| message.parts.len().saturating_sub(1));
        let [item, output, index] = message.place(at);
        let earlier = message.parts.iter().take(at);
        let earlier: Vec<Value> = earlier.flat_map(|part| part.notes.clone()).collect();
        let Some(part) = message.parts.get_mut(at).filter(|part| !part.is_done) else {
            return;
        };
        part.is_done = true;
        let place = || [item.clone(), output.clone(), index.clone()];
        if part.is_refusal {
            self.answer.event("response.refusal.done", || {
                let [item, output, index] = place();
                [item, output, index, ("refusal", json!(part.text))]
            });
        } else {
            let notes = &mut self.answer.notes;
            part.add_notes(self.sources.take_files(&part.text, notes));
            if is_last || part.cites_pages {
                let cited: Vec<Value> = earlier.into_iter().chain(part.notes.clone()).collect();
                let pages = self.sources.take_pages(&part.text, &cited, notes);
                part.notes.extend(pages);
            }
            self.answer.event("response.output_text.done", || {
                let [item, output, index] = place();
                let text = ("text", json!(part.text));
                [item, output, index, text, ("logprobs", json!([]))]
            });
            for (number, note) in part.notes.iter().enumerate() {
                self.answer
                    .event("response.output_text.annotation.added", || {
                        let [item, output, index] = place();
                        let number = ("annotation_index", json!(number));
                        [item, output, index, number, ("annotation", note.clone())]
                    });
            }
        }
        self.answer.event("response.content_part.done", || {
            [item, output, index, ("part", part.to_json())]
        });
    }

    pub(super) fn close_message(&mut self, mut message: OpenMessage, is_last: bool) {
        let count = message.parts.len();
        for at in 0..count {
            self.end_part(&mut message, Some(at), is_last && at + 1 == count);
        }
        let item = fields(message.to_item("completed"));
        self.answer
            .finish(message.index, item, serde_json::Map::new());
    }
}
