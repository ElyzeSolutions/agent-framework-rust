//! What the model thought.

use agent_framework_core::types::{Content, MergeMode, ReasoningContent};
use serde_json::{Map, Value, json};

use super::{Open, Output, fields, join, own};
use crate::failure::Result;
use crate::ids;

/// A thought that can still get text.
#[derive(Debug)]
pub(super) struct OpenReasoning {
    index: usize,
    id: String,
    provider_id: Option<String>,
    /// Which part of the provider each text is.
    parts: Vec<(Option<(bool, i64)>, String)>,
    encrypted: Option<String>,
}

fn encrypted(content: &Content, reasoning: &ReasoningContent) -> Option<String> {
    let own = reasoning.protected_data.as_deref();
    let own = own.filter(|data| !data.is_empty());
    let older = || {
        content
            .additional_properties
            .get("encrypted_content")?
            .as_str()
    };
    own.or_else(older).map(str::to_owned)
}

impl OpenReasoning {
    fn to_item(&self, status: &str) -> [(&'static str, Value); 5] {
        let summary = self.parts.iter();
        let summary = summary.map(|(_, text)| json!({"type": "summary_text", "text": text}));
        [
            ("type", json!("reasoning")),
            ("id", json!(self.id)),
            ("summary", summary.collect()),
            ("encrypted_content", json!(self.encrypted)),
            ("status", json!(status)),
        ]
    }

    fn place(&self, part: usize) -> [(&'static str, Value); 3] {
        [
            ("item_id", json!(self.id)),
            ("output_index", json!(self.index)),
            ("summary_index", json!(part)),
        ]
    }
}

impl Output {
    pub(super) fn reasoning(
        &mut self,
        content: &Content,
        reasoning: &ReasoningContent,
    ) -> Result<()> {
        let mut open = match self.open.take() {
            Some(Open::Reasoning(open))
                if reasoning.id.is_none() || reasoning.id == open.provider_id =>
            {
                open
            }
            other => {
                self.open = other;
                self.close(false);
                self.begin_reasoning(reasoning)
            }
        };
        if let Some(data) = encrypted(content, reasoning) {
            open.encrypted = Some(data);
        }
        let written = self.write_reasoning(&mut open, content, reasoning);
        self.open = Some(Open::Reasoning(open));
        written
    }

    fn begin_reasoning(&mut self, reasoning: &ReasoningContent) -> OpenReasoning {
        let id = reasoning.id.as_deref();
        let id = id.filter(|id| ids::is_valid(id) && !self.answer.has_item(id));
        let mut open = OpenReasoning {
            index: 0,
            id: id.map_or_else(|| self.answer.new_id("rs"), str::to_owned),
            provider_id: reasoning.id.clone(),
            parts: Vec::new(),
            encrypted: None,
        };
        open.index = self.answer.begin(fields(open.to_item("in_progress")));
        open
    }

    fn write_reasoning(
        &mut self,
        open: &mut OpenReasoning,
        content: &Content,
        reasoning: &ReasoningContent,
    ) -> Result<()> {
        let Some(text) = reasoning.text.as_deref() else {
            return Ok(());
        };
        if text.is_empty() && content.merge_mode != Some(MergeMode::Replace) {
            return Ok(());
        }
        let number = |key| own(content, key, None).and_then(Value::as_i64);
        let summary = number("summary_index").map(|number| (true, number));
        let key = summary.or_else(|| number("content_index").map(|number| (false, number)));
        let at = open.parts.iter().position(|(part, _)| *part == key);
        let at = at.unwrap_or_else(|| {
            let at = open.parts.len();
            let [item, output, index] = open.place(at);
            self.answer
                .event("response.reasoning_summary_part.added", || {
                    let part = json!({"type": "summary_text", "text": ""});
                    [item, output, index, ("part", part)]
                });
            open.parts.push((key, String::new()));
            at
        });
        let [item, output, index] = open.place(at);
        let Some((_, all)) = open.parts.get_mut(at) else {
            return Ok(());
        };
        let new = join(all, text, content.merge_mode)?;
        if !new.is_empty() {
            self.answer
                .event("response.reasoning_summary_text.delta", || {
                    [item, output, index, ("delta", Value::String(new))]
                });
        }
        Ok(())
    }

    pub(super) fn close_reasoning(&mut self, open: &OpenReasoning) {
        for (at, (_, text)) in open.parts.iter().enumerate() {
            let [item, output, index] = open.place(at);
            self.answer
                .event("response.reasoning_summary_text.done", || {
                    [item, output, index, ("text", json!(text))]
                });
            let [item, output, index] = open.place(at);
            self.answer
                .event("response.reasoning_summary_part.done", || {
                    let part = json!({"type": "summary_text", "text": text});
                    [item, output, index, ("part", part)]
                });
        }
        let item = fields(open.to_item("completed"));
        self.answer.finish(open.index, item, Map::new());
    }
}
