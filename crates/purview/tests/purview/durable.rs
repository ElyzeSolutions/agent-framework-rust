//! One run of a real agent with a history in the session.

use agent_framework_agent::ChatAgentBuilder;
use agent_framework_core::types::Message;
use agent_framework_core::{AgentExt as _, History, Session};
use agent_framework_testkit::{FakeClient, SessionLog, in_time, saved_history, say};
use futures_util::StreamExt as _;

pub const BLOCKED: &str = "Response blocked by policy";
pub const REPLY: &str = "model reply";
pub const PROMPT: &str = "hello there";

/// A model that gives one fixed answer.
pub fn model() -> FakeClient {
    FakeClient::new([say(REPLY)])
}

/// Runs the agent once. Returns the text that the caller got, and the texts in the history.
pub async fn run(agent: ChatAgentBuilder, is_streamed: bool) -> (String, Vec<String>) {
    let agent = agent.provider(History::new(SessionLog)).build().unwrap();
    let session = Session::new();
    let run = agent.run(PROMPT).session(&session);
    let text = if is_streamed {
        let mut stream = run.stream();
        let mut text = String::new();
        while let Some(update) = in_time(stream.next()).await {
            text += &update.unwrap().text();
        }
        text
    } else {
        in_time(run).await.unwrap().text()
    };
    let stored = saved_history(&session);
    let stored = stored.iter().map(Message::text).collect();
    (text, stored)
}
