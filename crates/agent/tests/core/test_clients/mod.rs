//! Tests of a client that need an agent, or the tool loop with the strategies of the compaction crate. The other tests of the file are at
//! the tool loop.
//!
//! In Python a request changes the messages of the caller: a summary comes in, and the messages that it replaces are hidden. Here the
//! caller keeps its messages, and the whole conversation is in `LoopAnswer::conversation`.

mod as_agent;
mod replacements;
mod run_settings;
mod summaries;

use agent_framework_compaction::{Phase, SummarizationStrategy, apply_compaction};
use agent_framework_core::types::{Content, Message, Role};
use agent_framework_core::{
    ChatContext, Compaction, CompactionStrategy, Middleware, MiddlewareFuture, Next, Tool,
};
use agent_framework_engine::LoopAnswer;
use agent_framework_testkit::{FakeClient, Play, options, say, tool};
use serde_json::json;

/// One model call without the tool loop.
fn direct(client: &FakeClient) -> Play {
    Play::new(client, options(&[])).config(|config| config.is_enabled = false)
}

/// Lets a model write `SUMMARY`, and keeps so many messages.
fn summarizer(target: usize) -> Compaction {
    let model = FakeClient::new((0..3).map(|_| say("SUMMARY")));
    let strategy = SummarizationStrategy::new(std::sync::Arc::new(model));
    let strategy = strategy.with_target_count(target).unwrap();
    Compaction::new(strategy.with_threshold(0))
}

/// Makes the messages smaller itself, before the rest of the chain.
struct Compacts(Compaction);

impl Compacts {
    fn new(strategy: impl CompactionStrategy + 'static) -> Self {
        Self(Compaction::new(strategy))
    }
}

impl Middleware<ChatContext> for Compacts {
    fn handle<'a>(
        &'a self,
        context: &'a mut ChatContext,
        next: Next<'a, ChatContext>,
    ) -> MiddlewareFuture<'a, ChatContext> {
        Box::pin(async move {
            apply_compaction(&mut context.request.messages, &self.0, Phase::InRun).await?;
            next.run(context).await
        })
    }
}

fn weather_call(call_id: &str, location: &str) -> Content {
    let arguments = json!({"location": location}).to_string();
    Content::function_call(call_id, "lookup_weather", arguments)
}

fn weather() -> Tool {
    tool("lookup_weather", &["location"], |values| {
        format!("Weather in {}: sunny", values["location"].as_str().unwrap())
    })
}

fn tool_text(text: &str) -> Message {
    Message::new(Role::TOOL, vec![text.into()])
}

/// The texts of the conversation that the model still sees.
fn shown(answer: &LoopAnswer) -> Vec<String> {
    let entries = answer.conversation.entries().iter();
    let shown = entries.filter(|entry| !entry.is_excluded());
    shown.map(|entry| entry.message.text()).collect()
}

/// The texts of the whole conversation.
fn all(answer: &LoopAnswer) -> Vec<String> {
    let entries = answer.conversation.entries().iter();
    entries.map(|entry| entry.message.text()).collect()
}
