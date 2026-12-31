//! Agents with a model that says "recorded" to each request.

use std::sync::Arc;

use agent_framework_agent::{ChatAgent, ChatAgentBuilder};
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, ChatResponse, JsonMap, Message,
};
use agent_framework_core::{Agent, ChatOptions, ChatRequest, ClientInfo};
use agent_framework_foundry_hosting::AgentSource;
use agent_framework_foundry_hosting_responses::{HistorySource, ResponsesHost, ResponsesRequest};
use agent_framework_testkit::{FakeClient, Reply};
use serde_json::Value;

use super::host_of;
use super::sessions::Sessions;

/// The conversation at the service of [`storing`].
pub(crate) const THREAD: &str = "service-thread-1";

/// A model whose service keeps nothing.
pub(crate) fn recording() -> FakeClient {
    let replies = (0..12).map(|_| agent_framework_testkit::say("recorded"));
    FakeClient::new(replies)
}

/// A model whose service keeps an answer when nobody says no.
pub(crate) fn storing() -> FakeClient {
    let answer = |request: &ChatRequest| {
        let mut answer: ChatResponse = agent_framework_testkit::say("recorded");
        if request.options.store != Some(false) {
            answer.conversation_id = Some(THREAD.to_owned());
        }
        answer
    };
    let client = FakeClient::new((0..12).map(|_| Reply::decide(answer)));
    client.with_info(ClientInfo {
        stores_by_default: true,
        ..ClientInfo::default()
    })
}

/// An agent with this model.
pub(crate) fn chat(client: &FakeClient) -> ChatAgentBuilder {
    ChatAgent::builder(client.clone())
}

/// An agent with this model and these options.
pub(crate) fn with_options(client: &FakeClient, options: &ChatOptions) -> ChatAgent {
    chat(client).options(options).build().unwrap()
}

pub(crate) fn storing_option(is_on: bool) -> ChatOptions {
    ChatOptions {
        store: Some(is_on),
        ..ChatOptions::default()
    }
}

/// Options with one more field that the framework does not know.
pub(crate) fn extra(name: &str, value: impl Into<Value>) -> ChatOptions {
    ChatOptions {
        extra: JsonMap::from_iter([(name.to_owned(), value.into())]),
        ..ChatOptions::default()
    }
}

pub(crate) fn shared(agent: impl Agent + 'static) -> AgentSource<ResponsesRequest> {
    AgentSource::new(agent).unwrap()
}

/// A host for an agent with a model, and its sessions.
pub(crate) fn kept(
    agent: impl Agent + 'static,
    history: HistorySource,
) -> (ResponsesHost, Sessions) {
    let sessions = Sessions::default();
    let host = host_of(shared(agent)).history(history);
    (host.sessions(Arc::new(sessions.clone())), sessions)
}

/// The texts of the messages of each request.
pub(crate) fn heard(client: &FakeClient) -> Vec<Vec<String>> {
    let requests = client.requests();
    let texts = |request: &ChatRequest| request.messages.visible().map(Message::text).collect();
    requests.iter().map(texts).collect()
}

pub(crate) fn store_options(client: &FakeClient) -> Vec<Option<bool>> {
    let requests = client.requests();
    requests.iter().map(|it| it.options.store).collect()
}

pub(crate) fn threads(client: &FakeClient) -> Vec<Option<String>> {
    let requests = client.requests();
    let threads = requests.iter();
    threads
        .map(|it| it.options.conversation_id.clone())
        .collect()
}

/// An answer of an agent that is made of these updates.
pub(crate) fn answer_of(updates: Vec<AgentResponseUpdate>) -> AgentResponse {
    AgentResponse::from_updates(updates).unwrap()
}
