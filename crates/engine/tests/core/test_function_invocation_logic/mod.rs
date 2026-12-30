//! The tool loop. The tests are in modules by topic.

mod basic;
mod calls;
mod identity;
mod invalidation;
mod parallel;

use agent_framework_core::types::{Content, FunctionCall, JsonMap, Message};
use serde_json::{Value, json};

/// A call with one text argument `arg1`.
fn call(call_id: &str, name: &str, arg1: &str) -> Content {
    Content::function_call(call_id, name, json!({"arg1": arg1}).to_string())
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
