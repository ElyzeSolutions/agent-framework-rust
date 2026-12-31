//! Tests of a client. In Python a client has the tool loop, the middleware and the compaction. Here [`ToolLoop`] puts them around it.
//!
//! The tests that need an agent or the strategies of the compaction crate are in the tests of the agent crate. The two tests of a counter
//! of a client without a strategy are in the tests of the clients crate.
//!
//! [`ToolLoop`]: agent_framework_engine::ToolLoop

mod compaction;
mod decisions;
mod history;
mod lifecycle;
mod requests;
mod strategies;
mod summaries;

use agent_framework_core::types::{Content, Message, Role};
use agent_framework_core::{Compaction, CompactionStrategy, Tool};
use agent_framework_engine::{LoopAnswer, LoopConfig};
use agent_framework_testkit::{FakeClient, Play, options, tool};
use serde_json::json;

/// One model call without the tool loop.
fn direct(client: &FakeClient) -> Play {
    Play::new(client, options(&[])).config(|config| config.is_enabled = false)
}

/// Compaction for all runs of a client.
fn compacts(strategy: impl CompactionStrategy + 'static) -> impl FnOnce(&mut LoopConfig) {
    |config| config.compaction = Compaction::new(strategy)
}

fn weather_call(call_id: &str, location: &str) -> Content {
    let arguments = json!({"location": location}).to_string();
    Content::function_call(call_id, "lookup_weather", arguments)
}

fn weather() -> Tool {
    tool("lookup_weather", &["location"], |arguments| {
        format!(
            "Weather in {}: sunny",
            arguments["location"].as_str().unwrap()
        )
    })
}

/// A question, and two calls that have their results.
fn two_finished_calls() -> Vec<Message> {
    let part = |role, content| Message::new(role, vec![content]);
    vec![
        Message::user("request"),
        part(Role::ASSISTANT, weather_call("call_1", "first")),
        part(
            Role::TOOL,
            Content::function_result("call_1", "first result"),
        ),
        part(Role::ASSISTANT, weather_call("call_2", "second")),
        part(
            Role::TOOL,
            Content::function_result("call_2", "second result"),
        ),
    ]
}

/// The whole conversation of a run: each text, and whether it is hidden.
fn conversation(answer: &LoopAnswer) -> Vec<(String, bool)> {
    let entries = answer.conversation.entries().iter();
    entries
        .map(|entry| (entry.message.text(), entry.is_excluded()))
        .collect()
}
