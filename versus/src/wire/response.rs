//! The `response` object around the output items.

use serde_json::{Value, json};

use crate::answer::Answer;

/// 14 November 2023, 22:13:20 UTC. A fixed time keeps the results stable.
const CREATED_AT: u64 = 1_700_000_000;

/// The answer and the parts of the request that the service repeats.
pub(crate) struct Envelope<'a> {
    answer: &'a Answer,
    number: usize,
    request: &'a Value,
}

impl<'a> Envelope<'a> {
    pub(crate) fn new(answer: &'a Answer, number: usize, request: &'a Value) -> Self {
        Self {
            answer,
            number,
            request,
        }
    }

    /// The object at the start of a stream.
    pub(crate) fn running(&self) -> Value {
        self.object("in_progress", &[], &Value::Null)
    }

    /// The object at the end.
    pub(crate) fn finished(&self, output: &[Value]) -> Value {
        let usage = self.answer.usage;
        let usage = json!({
            "input_tokens": usage.input,
            "input_tokens_details": {"cached_tokens": usage.cached, "cache_write_tokens": 0},
            "output_tokens": usage.output,
            "output_tokens_details": {"reasoning_tokens": usage.reasoning},
            "total_tokens": usage.input + usage.output,
        });
        self.object(
            self.status(),
            output,
            if self.answer.failed.is_some() {
                &Value::Null
            } else {
                &usage
            },
        )
    }

    /// The type of the event that ends the stream.
    pub(crate) fn last_event(&self) -> &'static str {
        match self.status() {
            "failed" => "response.failed",
            "incomplete" => "response.incomplete",
            _ => "response.completed",
        }
    }

    fn status(&self) -> &'static str {
        if self.answer.failed.is_some() {
            "failed"
        } else if self.answer.incomplete.is_some() {
            "incomplete"
        } else {
            "completed"
        }
    }

    fn object(&self, status: &str, output: &[Value], usage: &Value) -> Value {
        let done = status != "in_progress";
        let error = self.answer.failed.as_ref().filter(|_| done);
        let incomplete = self.answer.incomplete.as_ref().filter(|_| done);
        let model = self
            .answer
            .model
            .as_ref()
            .map_or_else(|| self.repeated("model", json!("")), |model| json!(model));
        json!({
            "id": format!("resp_{}", self.number),
            "object": "response",
            "created_at": CREATED_AT,
            "status": status,
            "background": false,
            "conversation": self.answer.conversation.as_ref().map(|id| json!({"id": id})),
            "error": error.map(|failure| json!({"code": failure.code, "message": failure.message})),
            "incomplete_details": incomplete.map(|reason| json!({"reason": reason})),
            "instructions": self.repeated("instructions", Value::Null),
            "max_output_tokens": self.repeated("max_output_tokens", Value::Null),
            "metadata": self.repeated("metadata", json!({})),
            "model": model,
            "output": output,
            "parallel_tool_calls": self.repeated("parallel_tool_calls", json!(true)),
            "previous_response_id": self.repeated("previous_response_id", Value::Null),
            "reasoning": self.repeated("reasoning", json!({"effort": null, "summary": null})),
            "service_tier": "default",
            "temperature": self.repeated("temperature", json!(1.0)),
            "text": self.repeated("text", json!({"format": {"type": "text"}, "verbosity": "medium"})),
            "tool_choice": self.repeated("tool_choice", json!("auto")),
            "tools": self.repeated("tools", json!([])),
            "top_logprobs": 0,
            "top_p": self.repeated("top_p", json!(1.0)),
            "truncation": "disabled",
            "usage": usage,
            "user": self.repeated("user", Value::Null),
        })
    }

    fn repeated(&self, field: &str, default: Value) -> Value {
        self.request
            .get(field)
            .filter(|value| !value.is_null())
            .cloned()
            .unwrap_or(default)
    }
}
