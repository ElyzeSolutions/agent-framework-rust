//! Messages as events of the baseline conventions.

use std::time::{Duration, SystemTime};

use agent_framework_core::telemetry::MessageEvent;
use agent_framework_core::types::{Content, Message, Role};
use serde_json::{Map, Value, json};

use crate::content::{arguments, response};

/// The time between two events of one request. An exporter that cuts nanoseconds still sees the order.
const STEP: Duration = Duration::from_micros(1);

/// Makes events with rising times. It looks at the clock only once.
struct Series<'a> {
    provider: &'a str,
    time: SystemTime,
    events: Vec<MessageEvent>,
}

impl<'a> Series<'a> {
    fn new(provider: &'a str) -> Self {
        Self {
            provider,
            time: SystemTime::now(),
            events: Vec::new(),
        }
    }

    fn push(&mut self, name: &'static str, body: Value) {
        let event = MessageEvent::new(name, self.provider, body, self.time);
        self.events.push(event);
        self.time += STEP;
    }
}

/// The name of the event for a message of this role.
fn event_name(role: &Role) -> Option<&'static str> {
    Some(match role.as_str() {
        "system" => "gen_ai.system.message",
        "user" => "gen_ai.user.message",
        "assistant" => "gen_ai.assistant.message",
        "tool" => "gen_ai.tool.message",
        _ => return None,
    })
}

/// The events for the instructions and the messages of a request.
pub(crate) fn of_request<'a>(
    provider: &str,
    instructions: &[String],
    messages: impl IntoIterator<Item = &'a Message>,
) -> Vec<MessageEvent> {
    let mut series = Series::new(provider);
    for text in instructions {
        series.push("gen_ai.system.message", json!({"content": text}));
    }
    for message in messages {
        let Some(name) = event_name(&message.role) else {
            continue;
        };
        if message.role == Role::TOOL {
            for content in &message.contents {
                if let Some(result) = content.as_function_result()
                    && !result.call_id.is_empty()
                {
                    let content = response(result.result.as_ref());
                    series.push(name, json!({"id": result.call_id, "content": content}));
                }
            }
            continue;
        }
        let mut body = text_of(message);
        if message.role == Role::ASSISTANT {
            add_tool_calls(&mut body, message);
        }
        series.push(name, Value::Object(body));
    }
    series.events
}

/// The events for the messages of an answer. The conventions want a reason of the end, so there are none without it.
pub(crate) fn of_answer(
    provider: &str,
    messages: &[Message],
    finish_reason: Option<&str>,
) -> Vec<MessageEvent> {
    let Some(reason) = finish_reason else {
        return Vec::new();
    };
    let mut series = Series::new(provider);
    for (index, message) in messages.iter().enumerate() {
        let mut body = text_of(message);
        if message.role != Role::ASSISTANT {
            body.insert("role".to_owned(), message.role.as_str().into());
        }
        add_tool_calls(&mut body, message);
        let body = json!({"index": index, "finish_reason": reason, "message": body});
        series.push("gen_ai.choice", body);
    }
    series.events
}

fn text_of(message: &Message) -> Map<String, Value> {
    let text = message.text();
    let mut body = Map::new();
    if !text.is_empty() {
        body.insert("content".to_owned(), text.into());
    }
    body
}

fn add_tool_calls(body: &mut Map<String, Value>, message: &Message) {
    let calls = message
        .contents
        .iter()
        .filter_map(Content::as_function_call);
    let calls = calls.filter(|call| !call.call_id.is_empty() && !call.name.is_empty());
    let calls: Vec<Value> = calls
        .map(|call| {
            let function =
                json!({"name": call.name, "arguments": arguments(call.arguments.as_ref())});
            json!({"id": call.call_id, "type": "function", "function": function})
        })
        .collect();
    if !calls.is_empty() {
        body.insert("tool_calls".to_owned(), calls.into());
    }
}
