//! Bodies of the service, and what the parser makes of them.

use agent_framework_anthropic::response::{AnswerContext, read_body, read_events};
use agent_framework_core::types::{ChatResponse, ChatResponseUpdate, Content, Error, Result};
use agent_framework_transport::Body;
use futures_util::StreamExt as _;
use serde_json::{Value, json};

use crate::requests::{events_text, message, run};

pub fn read(answer: &Value, context: &AnswerContext) -> Result<ChatResponse> {
    read_body(answer.to_string().as_bytes(), context)
}

/// The contents of a whole answer with these blocks. Calls in it are complete.
pub fn contents(blocks: Value) -> Vec<Content> {
    let answer = read(&message(blocks, "tool_use"), &AnswerContext::default()).unwrap();
    only_message(answer)
}

/// The content of one block.
pub fn content(block: Value) -> Content {
    let [content] = <[_; 1]>::try_from(contents(json!([block]))).unwrap();
    content
}

pub fn only_message(answer: ChatResponse) -> Vec<Content> {
    let [message] = <[_; 1]>::try_from(answer.messages).unwrap();
    message.contents
}

/// All that a reader of a stream sees.
pub struct Read {
    pub updates: Vec<ChatResponseUpdate>,
    pub end: Result<ChatResponse>,
}

impl Read {
    pub fn answer(&self) -> &ChatResponse {
        self.end.as_ref().unwrap()
    }

    pub fn error(&self) -> &Error {
        self.end.as_ref().unwrap_err()
    }

    /// The contents of the answer when it has one message.
    pub fn contents(&self) -> Vec<Content> {
        only_message(self.answer().clone())
    }

    /// The contents of all updates between the start and the end of the message.
    pub fn parts(&self) -> Vec<Content> {
        let updates = self.updates.iter();
        let contents = updates.flat_map(|update| &update.contents);
        contents
            .filter(|content| content.as_usage().is_none())
            .cloned()
            .collect()
    }
}

/// Reads all of a stream.
pub async fn collect(mut stream: agent_framework_core::ChatStream) -> Read {
    let mut updates = Vec::new();
    while let Some(Ok(update)) = stream.next().await {
        updates.push(update);
    }
    let end = stream.finish().await;
    Read { updates, end }
}

pub fn read_stream(body: impl Into<bytes::Bytes>, context: AnswerContext) -> Read {
    let body = Body::full(body);
    run(async { collect(read_events(body, context)).await })
}

/// Reads exactly these events.
pub fn stream(events: &[Value]) -> Read {
    read_stream(events_text(events), AnswerContext::default())
}

/// Reads these events between the start and the end of an answer.
pub fn stream_blocks(events: &[Value], stop_reason: &str) -> Read {
    stream(&around(events, stop_reason))
}

pub fn around(events: &[Value], stop_reason: &str) -> Vec<Value> {
    turn("msg_123", events, stop_reason)
}

/// A complete stream of a message with this id.
pub fn turn(id: &str, events: &[Value], stop_reason: &str) -> Vec<Value> {
    let mut all = vec![start(id)];
    all.extend_from_slice(events);
    all.push(delta_of_message(stop_reason));
    all.push(json!({"type": "message_stop"}));
    all
}

pub fn start(id: &str) -> Value {
    json!({"type": "message_start", "message": {
        "id": id, "type": "message", "role": "assistant", "model": "claude-test", "content": [],
        "stop_reason": null, "usage": {"input_tokens": 10, "output_tokens": 1},
    }})
}

pub fn delta_of_message(stop_reason: &str) -> Value {
    json!({
        "type": "message_delta",
        "delta": {"stop_reason": stop_reason, "stop_sequence": null},
        "usage": {"output_tokens": 25},
    })
}

pub fn open_block(index: i64, block: Value) -> Value {
    json!({"type": "content_block_start", "index": index, "content_block": block})
}

pub fn delta(index: i64, delta: Value) -> Value {
    json!({"type": "content_block_delta", "index": index, "delta": delta})
}

pub fn input_delta(index: i64, text: &str) -> Value {
    delta(
        index,
        json!({"type": "input_json_delta", "partial_json": text}),
    )
}

pub fn close_block(index: i64) -> Value {
    json!({"type": "content_block_stop", "index": index})
}

/// A block that is complete when it starts.
pub fn full_block(index: i64, block: Value) -> [Value; 2] {
    [open_block(index, block), close_block(index)]
}

pub fn call_block(kind: &str, id: &str, name: &str) -> Value {
    json!({"type": kind, "id": id, "name": name, "input": {}})
}

pub fn text_events(index: i64, text: &str) -> [Value; 2] {
    full_block(index, json!({"type": "text", "text": text}))
}
