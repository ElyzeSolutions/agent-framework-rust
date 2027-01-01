//! Tests of the loop that have no counterpart in the Python version.
#![cfg(test)]

mod approval_authority;
mod broken_calls;
mod call_parts;
mod equal_things;
mod events;
mod forced_arguments;
mod given_ids;
mod hidden_arguments;
mod hidden_halves;
mod hidden_tools;
mod hostile_input;
mod injection;
mod late_messages;
mod late_messages_kept;
mod later_turns;
mod limits;
mod middleware;
mod observer_stops;
mod options;
mod progress;
mod question;
mod recovery;
mod requests;
mod rules;
mod stop;
mod tasks;
mod tool_gate;

use std::sync::Arc;

use agent_framework_core::Tool;
use agent_framework_core::types::{ChatResponse, Content, JsonMap};
use agent_framework_testkit::tool;
use serde_json::json;
use tokio::sync::Notify;

/// A call without arguments.
fn call(call_id: &str, name: &str) -> Content {
    Content::function_call(call_id, name, JsonMap::new())
}

/// A tool without arguments that gives this text.
fn gives(name: &str, text: &'static str) -> Tool {
    tool(name, &[], move |_| text.to_owned())
}

/// A tool that tells when it starts and never ends.
fn endless(name: &str) -> (Tool, Arc<Notify>) {
    let started = Arc::new(Notify::new());
    let signal = Arc::clone(&started);
    let schema = json!({"type": "object"});
    let tool = Tool::with_schema(name, "", schema, move |_: JsonMap, _| {
        signal.notify_one();
        std::future::pending::<String>()
    });
    (tool, started)
}

/// The same answer in this conversation of the service.
fn with_conversation(mut response: ChatResponse, id: &str) -> ChatResponse {
    response.conversation_id = Some(id.to_owned());
    response
}
