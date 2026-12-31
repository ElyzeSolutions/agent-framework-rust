//! The events for what happens in a workflow.

use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Content, Message};
use agent_framework_workflows::{DataValue, ErrorDetails, RequestInfo, WorkflowEvent};
use serde_json::{Value, json};

use super::agent::Place;
use super::{Mapper, message, seconds, short_id, text_part, timestamp};
use crate::entity::input_schema;
use crate::json::Json as _;

fn text_of(details: &ErrorDetails, is_hidden: bool) -> String {
    if is_hidden {
        return "It failed".to_owned();
    }
    match &details.extra {
        Some(extra) if !extra.is_empty() => {
            format!(
                "{} (extra: {})",
                details.message,
                Value::Object(extra.clone())
            )
        }
        // The workflow keeps the text back when sensitive data is off. The event `error` at the end of the run has it.
        _ if details.message == details.error_type => {
            format!(
                "It failed with an error of the kind `{}`. The event `error` has the reason.",
                details.error_type
            )
        }
        _ => details.message.clone(),
    }
}

/// The value for the screen. A value without a JSON form gives only its type.
fn show(data: &DataValue) -> Value {
    data.to_json()
        .unwrap_or_else(|_| format!("{data:?}").into())
}

/// The words of a value: messages and answers as their text, all else as JSON.
fn words(data: &DataValue) -> String {
    if let Some(answer) = data.downcast_ref::<AgentResponse>() {
        return answer.text();
    }
    if let Some(message) = data.downcast_ref::<Message>() {
        return message_words(message);
    }
    if let Some(messages) = data.downcast_ref::<Vec<Message>>() {
        let texts: Vec<String> = messages.iter().map(message_words).collect();
        return texts.join("\n");
    }
    match show(data) {
        Value::String(text) => text,
        Value::Array(items) => {
            let texts = items.iter().map(|item| match item {
                Value::String(text) => text.clone(),
                other => json_words(other),
            });
            texts.collect::<Vec<_>>().join("\n")
        }
        other => json_words(&other),
    }
}

fn message_words(message: &Message) -> String {
    let text = message.text();
    if text.is_empty() {
        // For example a message with only an image.
        let kinds: Vec<&str> = message.contents.iter().map(Content::type_name).collect();
        return format!("[{}]", kinds.join(", "));
    }
    text
}

/// JSON with line breaks. A message that came from a checkpoint is JSON too, and then its text is enough.
fn json_words(value: &Value) -> String {
    if value.at("role").is_string() && value.at("contents").is_array() {
        let message = serde_json::from_value::<Message>(value.clone());
        if let Ok(message) = message {
            return message_words(&message);
        }
    }
    serde_json::to_string_pretty(value).unwrap_or_default()
}

/// The form for the answer of a person. A simple value goes into a field `response`, because the screen makes a field for each part
/// of an object.
fn forms(question: &RequestInfo, known: Option<&Value>) -> (Value, Value) {
    let content: Option<Content> = question.data.get();
    let is_approval = content.is_some_and(|content| content.as_approval_request().is_some());
    let answer = match known {
        Some(schema) => schema.clone(),
        None if is_approval => json!({
            "type": "object",
            "properties": { "approved": { "type": "boolean", "description": "The call may run" } },
            "required": ["approved"],
        }),
        None => input_schema(&question.response_type),
    };
    let form = if answer.at("type") == "object" {
        answer.clone()
    } else {
        json!({ "type": "object", "properties": { "response": answer }, "required": ["response"] })
    };
    (form, answer)
}

impl Mapper {
    /// An event of a workflow. For a question, the schema says what the answer looks like; without one the type of the answer does.
    pub fn workflow(&mut self, event: &WorkflowEvent, answer: Option<&Value>) -> Vec<Value> {
        match event {
            WorkflowEvent::Started => return self.start(),
            WorkflowEvent::Failed { details } => {
                let event = self.fail(&text_of(details, self.hides_errors));
                return vec![event];
            }
            WorkflowEvent::Output { executor_id, data } => {
                self.push_output("output", executor_id, data);
            }
            WorkflowEvent::Intermediate { executor_id, data } => {
                self.push_output("intermediate", executor_id, data);
            }
            WorkflowEvent::ExecutorInvoked { executor_id, .. } => {
                let id = short_id(&format!("exec_{executor_id}_"), 8);
                let place = self.next_place();
                self.executors
                    .insert(executor_id.to_string(), (id.clone(), place));
                self.push_executor(executor_id, "in_progress", &Value::Null, &Value::Null);
            }
            WorkflowEvent::ExecutorCompleted { executor_id, data } => {
                let result: Value = data.iter().map(show).collect();
                self.push_executor(executor_id, "completed", &result, &Value::Null);
                self.close_executor(executor_id);
            }
            WorkflowEvent::ExecutorFailed {
                executor_id,
                details,
            } => {
                // The screen shows a text. For an object it says only "[object Object]".
                let error = Value::from(text_of(details, self.hides_errors));
                self.push_executor(executor_id, "failed", &Value::Null, &error);
                self.close_executor(executor_id);
            }
            WorkflowEvent::Request(question) => self.push_request(question, answer),
            WorkflowEvent::Status { state } => self.push_info("status", &json!({ "state": state })),
            WorkflowEvent::Warning { message, .. } => {
                self.push_info("warning", &json!({ "message": message }));
            }
            other => {
                let executor = other.executor_id();
                let data = json!({
                    "event_type": other.name(),
                    "data": other.data().map(show),
                    "executor_id": executor,
                    "timestamp": timestamp(),
                });
                self.push(json!({
                    "type": "response.workflow_event.completed",
                    "data": data,
                    "executor_id": executor,
                    "item_id": self.item_id,
                    "output_index": self.place(),
                }));
            }
        }
        self.take()
    }

    fn push_output(&mut self, name: &str, executor: &str, data: &DataValue) {
        let metadata = json!({
            "workflow_event_type": name,
            "workflow_output_kind": if name == "output" { "terminal" } else { "intermediate" },
            "executor_id": executor,
        });
        if let Some(update) = data.downcast_ref::<AgentResponseUpdate>() {
            self.push_contents(&update.contents, Some(&Place { executor, metadata }));
            return;
        }
        let mut item = message(
            &short_id("msg_", 8),
            "completed",
            &[text_part(&words(data), false)],
        );
        item.set("metadata", metadata);
        let place = self.next_place();
        self.push(
            json!({ "type": "response.output_item.added", "item": item, "output_index": place }),
        );
    }

    /// The end of an executor has the item and the place of its beginning, also when others began after it.
    fn push_executor(&mut self, executor: &str, status: &str, result: &Value, error: &Value) {
        let known = self.executors.get(executor).cloned();
        let (id, place) =
            known.unwrap_or_else(|| (format!("exec_{executor}_unknown"), self.place()));
        let is_new = status == "in_progress";
        self.push(json!({
            "type": if is_new { "response.output_item.added" } else { "response.output_item.done" },
            "output_index": place,
            "item": {
                "type": "executor_action",
                "id": id,
                "executor_id": executor,
                "status": status,
                "metadata": {},
                "result": result,
                "error": error,
            },
            "created_at": seconds(),
        }));
    }

    /// A later text of this executor begins a new message.
    fn close_executor(&mut self, executor: &str) {
        if let Some((id, _)) = self.executors.remove(executor)
            && self.message.as_ref().is_some_and(|open| open.id == id)
        {
            self.message = None;
        }
    }

    fn push_request(&mut self, question: &RequestInfo, answer: Option<&Value>) {
        let data = match show(&question.data) {
            Value::Object(fields) => Value::Object(fields),
            Value::Null => json!({}),
            Value::String(text) => json!({ "raw": text }),
            other => json!({ "raw": other.to_string() }),
        };
        let (form, answer) = forms(question, answer);
        self.push(json!({
            "type": "response.request_info.requested",
            "request_id": question.request_id,
            "source_executor_id": question.source_executor_id,
            "request_type": question.data.data_type().to_string(),
            "request_data": data,
            "request_schema": form,
            "response_schema": answer,
            "item_id": self.item_id,
            "output_index": self.place(),
            "timestamp": timestamp(),
        }));
    }

    fn push_info(&mut self, name: &str, data: &Value) {
        let data = json!({
            "trace_type": "workflow_info",
            "event_type": name,
            "data": data,
            "timestamp": timestamp(),
        });
        self.push_trace(&data, Some(&short_id("workflow_info_", 8)));
    }
}
