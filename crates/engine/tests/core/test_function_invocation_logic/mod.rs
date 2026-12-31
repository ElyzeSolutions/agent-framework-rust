//! The tool loop. The tests are in modules by topic.

mod after_limit;
mod approvals;
mod basic;
mod calls;
mod compaction;
mod consent;
mod consent_settlement;
mod conversation_id;
mod duration;
mod end_of_run;
mod error_texts;
mod errors_in_a_row;
mod host_tools;
mod identity;
mod invalidation;
mod limits;
mod live_tools;
mod live_tools_list;
mod parallel;
mod settings;
mod switched_off;
mod test_public_function_invocation_stream_lifecycle;
mod test_update_conversation_id;
mod tool_middleware;
mod unknown;
mod usage;

use agent_framework_core::Tool;
use agent_framework_core::types::{ChatResponse, Content, FunctionCall, JsonMap, Message};
use agent_framework_testkit::tool;
use serde_json::{Value, json};

/// A text that must not leave the process.
const PRIVATE: &str = "test-token-value at /srv/private/tool.py";

/// The text of a last answer in which the model said nothing.
const FALLBACK: &str = "Function invocation limit reached before a final answer could be produced.";

/// The tool `lookup` with one text argument `key`.
fn lookup() -> Tool {
    let run = |arguments: &JsonMap| format!("Value for {}", arg(arguments, "key"));
    tool("lookup", &["key"], run)
}

/// A call of [`lookup`].
fn key_call(call_id: &str, key: &str) -> Content {
    Content::function_call(call_id, "lookup", json!({"key": key}).to_string())
}

/// A call with one text argument `arg1`.
fn call(call_id: &str, name: &str, arg1: &str) -> Content {
    Content::function_call(call_id, name, json!({"arg1": arg1}).to_string())
}

/// The same answer in this conversation of the service.
fn with_conversation(mut response: ChatResponse, id: &str) -> ChatResponse {
    response.conversation_id = Some(id.to_owned());
    response
}

/// A call without arguments.
fn empty_call(call_id: &str, name: &str) -> Content {
    Content::function_call(call_id, name, JsonMap::new())
}

/// The answer of a tool with one text argument `arg1`.
fn processed(arguments: &JsonMap) -> String {
    format!("Processed {}", arg(arguments, "arg1"))
}

/// A text argument.
fn arg<'a>(arguments: &'a JsonMap, name: &str) -> &'a str {
    arguments.get(name).and_then(Value::as_str).unwrap()
}

/// All calls of functions in these messages.
fn function_calls<'a>(messages: impl IntoIterator<Item = &'a Message>) -> Vec<&'a FunctionCall> {
    let contents = messages.into_iter().flat_map(|message| &message.contents);
    contents.filter_map(Content::as_function_call).collect()
}
