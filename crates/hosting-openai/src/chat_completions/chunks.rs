//! A run as chunks.

use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, JsonMap, Result};
use agent_framework_hosting::{HostError, sse};
use serde_json::{Value, json};

use super::CompletionHead;
use super::answer::usage;
use super::parts::{Parts, finish_reason, is_shown, open_calls};

/// One step of an answer that comes in chunks.
#[derive(Debug, Clone, PartialEq)]
pub enum CompletionEvent {
    /// A chunk.
    Chunk(Value),
    /// The run failed. This is the last event.
    Failed(HostError),
    /// The answer is complete. This is the last event.
    Done,
}

impl CompletionEvent {
    /// The form in a stream of events.
    #[must_use]
    pub fn to_sse(&self) -> String {
        let data = match self {
            Self::Chunk(chunk) => sse::data(chunk),
            Self::Failed(error) => sse::data(&error.to_json()),
            Self::Done => return sse::DONE.to_owned(),
        };
        // JSON always has a form as text.
        data.unwrap_or_default()
    }
}

/// Makes the chunks of one answer: [`start`](Self::start), [`update`](Self::update) for each piece, then [`finish`](Self::finish).
///
/// The calls that the caller must run come at the end, when the answer is complete. A client can run them at once.
#[derive(Debug)]
pub struct CompletionChunks {
    head: CompletionHead,
    parts: Parts,
    has_usage: bool,
    is_empty: bool,
    message_id: Option<String>,
}

impl CompletionChunks {
    /// The chunks of a new answer. With `include_usage` the last one has the counts.
    #[must_use]
    pub fn new(head: CompletionHead, include_usage: bool) -> Self {
        Self {
            head,
            parts: Parts::default(),
            has_usage: include_usage,
            is_empty: true,
            message_id: None,
        }
    }

    fn chunk(&self, choices: Value, usage: Value) -> CompletionEvent {
        let mut chunk = json!({
            "id": self.head.id,
            "object": "chat.completion.chunk",
            "created": self.head.created,
            "model": self.head.model,
            "service_tier": self.head.service_tier,
            "choices": choices,
        });
        if let Some(fields) = chunk.as_object_mut().filter(|_| self.has_usage) {
            fields.insert("usage".to_owned(), usage);
        }
        CompletionEvent::Chunk(chunk)
    }

    fn delta(&self, delta: JsonMap, finish_reason: Option<&str>) -> CompletionEvent {
        let choice = json!({
            "index": 0,
            "delta": delta,
            "logprobs": null,
            "finish_reason": finish_reason,
        });
        self.chunk(Value::Array(vec![choice]), Value::Null)
    }

    /// The first chunk. It has only the role.
    #[must_use]
    pub fn start(&self) -> CompletionEvent {
        let mut delta = JsonMap::new();
        delta.insert("role".to_owned(), json!("assistant"));
        delta.insert("content".to_owned(), json!(""));
        self.delta(delta, None)
    }

    /// The chunks of one piece.
    ///
    /// # Errors
    ///
    /// The API has no form for the piece. Stop the run then.
    pub fn update(&mut self, update: &AgentResponseUpdate) -> Result<Vec<CompletionEvent>> {
        if !is_shown(update.role.as_ref()) {
            return Ok(Vec::new());
        }
        if update.message_id.is_some() && update.message_id != self.message_id {
            self.message_id.clone_from(&update.message_id);
            self.parts.begin();
        }
        let mut chunks = Vec::new();
        for content in &update.contents {
            if let Some(piece) = self.parts.piece(content)? {
                self.is_empty = false;
                chunks.push(self.delta(piece, None));
            }
        }
        Ok(chunks)
    }

    /// The last chunks, for the whole answer of the run.
    ///
    /// # Errors
    ///
    /// The API has no form for the answer.
    pub fn finish(&mut self, answer: &AgentResponse) -> Result<Vec<CompletionEvent>> {
        let mut chunks = Vec::new();
        // Some agents give no pieces, only the whole answer.
        if self.is_empty {
            let messages = answer.messages.iter();
            let messages = messages.filter(|message| is_shown(Some(&message.role)));
            for content in messages.flat_map(|message| &message.contents) {
                self.parts.begin();
                if let Some(piece) = self.parts.piece(content)? {
                    chunks.push(self.delta(piece, None));
                }
            }
        }
        let calls = open_calls(answer)?;
        let reason = finish_reason(answer, !calls.is_empty());
        for (index, mut call) in calls.into_iter().enumerate() {
            if let Some(fields) = call.as_object_mut() {
                fields.insert("index".to_owned(), json!(index));
            }
            let mut delta = JsonMap::new();
            delta.insert("tool_calls".to_owned(), Value::Array(vec![call]));
            chunks.push(self.delta(delta, None));
        }
        chunks.push(self.delta(JsonMap::new(), Some(reason)));
        if self.has_usage {
            chunks.push(self.chunk(json!([]), usage(answer)));
        }
        chunks.push(CompletionEvent::Done);
        Ok(chunks)
    }
}
