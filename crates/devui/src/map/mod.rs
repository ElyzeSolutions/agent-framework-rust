//! What happens in a run, as the events that the screen reads.
//!
//! The events have the form of the Responses API of `OpenAI`. What this API cannot say comes in own events of the screen, for example
//! `response.function_result.complete`.

mod agent;
mod content;
mod summary;
mod workflow;

use std::collections::HashMap;
use std::time::{SystemTime, UNIX_EPOCH};

use agent_framework_core::types::UsageDetails;
use agent_framework_transport::iso_time;
use serde_json::{Value, json};
use uuid::Uuid;

use self::summary::Summary;
use crate::json::Json as _;

/// Makes the events of one response.
///
/// It also collects the text and the calls while it makes the events, so the last event has the whole response.
#[derive(Debug)]
pub struct Mapper {
    response_id: String,
    model: String,
    /// The item of the events that belong to no message.
    item_id: String,
    sequence: u64,
    /// The place of the newest item. Nothing before the first one.
    output: Option<u64>,
    content: u64,
    message: Option<OpenMessage>,
    /// The metadata of the newest message of a workflow.
    message_metadata: Option<Value>,
    /// The id of the newest call. A later part of a call can come without its id.
    newest_call: Option<String>,
    /// The item and the place of each executor that works.
    executors: HashMap<String, (String, u64)>,
    usage: Option<UsageDetails>,
    failure: Option<String>,
    hides_errors: bool,
    summary: Summary,
    /// The events of the call that runs now.
    made: Vec<Value>,
}

/// The message that gets the next text.
#[derive(Debug, Clone)]
struct OpenMessage {
    id: String,
    place: u64,
    /// The kind of its newest part. An executor has no part yet.
    is_refusal: Option<bool>,
}

pub(crate) fn short_id(prefix: &str, length: usize) -> String {
    let id = Uuid::new_v4().simple().to_string();
    format!("{prefix}{}", id.get(..length).unwrap_or(&id))
}

/// The time in seconds.
fn seconds() -> f64 {
    let time = SystemTime::now().duration_since(UNIX_EPOCH);
    time.map_or(0.0, |time| time.as_secs_f64())
}

fn timestamp() -> String {
    iso_time(SystemTime::now(), 6)
}

impl Mapper {
    /// Begins a response. Without an id it gets a new one.
    #[must_use]
    pub fn new(response_id: Option<&str>, model: Option<&str>) -> Self {
        Self {
            response_id: response_id.map_or_else(|| short_id("resp_", 12), str::to_owned),
            model: model.unwrap_or("devui").to_owned(),
            item_id: short_id("msg_", 8),
            sequence: 0,
            output: None,
            content: 0,
            message: None,
            message_metadata: None,
            newest_call: None,
            executors: HashMap::new(),
            usage: None,
            failure: None,
            hides_errors: false,
            summary: Summary::default(),
            made: Vec::new(),
        }
    }

    /// The reader sees that a part of a workflow failed, and not why.
    #[must_use]
    pub const fn without_error_texts(mut self) -> Self {
        self.hides_errors = true;
        self
    }

    /// The id of the response.
    #[must_use]
    pub fn response_id(&self) -> &str {
        &self.response_id
    }

    /// Adds an event. It gets the next number.
    fn push(&mut self, mut event: Value) {
        self.sequence += 1;
        if let Some(fields) = event.as_object_mut() {
            fields.insert("sequence_number".to_owned(), self.sequence.into());
        }
        self.summary.see(&event);
        self.made.push(event);
    }

    fn take(&mut self) -> Vec<Value> {
        std::mem::take(&mut self.made)
    }

    /// The place of the newest item.
    fn place(&self) -> u64 {
        self.output.unwrap_or_default()
    }

    fn next_place(&mut self) -> u64 {
        let place = self.output.map_or(0, |place| place + 1);
        self.output = Some(place);
        place
    }

    fn show(&self, status: &str, output: &[Value]) -> Value {
        let error = self.failure.as_ref().filter(|_| status == "failed");
        let error = error.map(|message| json!({ "message": message, "code": "server_error" }));
        json!({
            "id": self.response_id,
            "object": "response",
            "created_at": seconds(),
            "model": self.model,
            "output": output,
            "status": status,
            "error": error,
            "usage": null,
            "parallel_tool_calls": false,
            "tool_choice": "none",
            "tools": [],
        })
    }

    /// The run began.
    pub fn start(&mut self) -> Vec<Value> {
        let response = self.show("in_progress", &[]);
        self.push(json!({ "type": "response.created", "response": response }));
        self.push(json!({ "type": "response.in_progress", "response": response }));
        self.take()
    }

    /// The run failed. The event does not go to the reader now: [`finish`](Self::finish) gives the only last event of a response, and it
    /// has the text that came before the failure. The first failure counts.
    pub fn fail(&mut self, message: &str) -> Value {
        self.failure.get_or_insert_with(|| message.to_owned());
        json!({
            "type": "response.failed",
            "response": self.show("failed", &[]),
            "sequence_number": self.sequence + 1,
        })
    }

    /// Something went wrong, and the reader sees it at once.
    pub fn error(&mut self, message: &str, code: Option<&str>) -> Vec<Value> {
        self.push(json!({ "type": "error", "message": message, "code": code, "param": null }));
        self.take()
    }

    /// A finished span.
    pub fn trace(&mut self, span: &Value) -> Vec<Value> {
        self.push_trace(span, None);
        self.take()
    }

    fn push_trace(&mut self, data: &Value, span_id: Option<&str>) {
        self.push(json!({
            "type": "response.trace.completed",
            "data": data,
            "span_id": span_id,
            "item_id": self.item_id,
            "output_index": self.place(),
        }));
    }

    /// The whole response: all calls, then all messages in the order in which they began.
    #[must_use]
    pub fn response(&self) -> Value {
        let mut output = self.summary.items();
        if output.is_empty() && self.failure.is_none() {
            output.push(message(
                &short_id("msg_", 8),
                "completed",
                &[text_part("", false)],
            ));
        }
        let status = if self.failure.is_some() {
            "failed"
        } else {
            "completed"
        };
        let mut response = self.show(status, &output);
        if let Some(usage) = &self.usage {
            response.set("usage", show_usage(usage));
        }
        response
    }

    /// The last event of the response.
    pub fn finish(&mut self) -> Value {
        self.sequence += 1;
        let kind = if self.failure.is_some() {
            "failed"
        } else {
            "completed"
        };
        json!({
            "type": format!("response.{kind}"),
            "response": self.response(),
            "sequence_number": self.sequence,
        })
    }

    /// The last event of a response that somebody stopped.
    pub fn cancel(&mut self) -> Value {
        self.sequence += 1;
        json!({
            "type": "response.cancelled",
            "response_id": self.response_id,
            "message": "Execution cancelled by user",
            "sequence_number": self.sequence,
        })
    }
}

fn message(id: &str, status: &str, content: &[Value]) -> Value {
    json!({ "type": "message", "id": id, "role": "assistant", "content": content, "status": status })
}

fn text_part(text: &str, is_refusal: bool) -> Value {
    if is_refusal {
        json!({ "type": "refusal", "refusal": text })
    } else {
        json!({ "type": "output_text", "text": text, "annotations": [] })
    }
}

fn show_usage(usage: &UsageDetails) -> Value {
    let count = |name: &str| usage.get(name).unwrap_or(0);
    let (input, output) = (count(UsageDetails::INPUT), count(UsageDetails::OUTPUT));
    json!({
        "input_tokens": input,
        "output_tokens": output,
        "total_tokens": usage.get(UsageDetails::TOTAL).unwrap_or_else(|| input.saturating_add(output)),
        "input_tokens_details": {
            "cached_tokens": count(UsageDetails::CACHE_READ),
            "cache_write_tokens": count(UsageDetails::CACHE_CREATION),
        },
        "output_tokens_details": { "reasoning_tokens": count(UsageDetails::REASONING) },
    })
}
