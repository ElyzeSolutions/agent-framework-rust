//! An agent behind a tool.

use std::sync::{Arc, Mutex};

use agent_framework_agent::{
    ChatAgent, ChatAgentBuilder, MemorySessionStore, SessionKey, SessionStore,
};
use agent_framework_core::types::{JsonMap, Result};
use agent_framework_core::{BoxFuture, ChatRequest, Session, StopToken};
use agent_framework_hosting::Owner;
use agent_framework_hosting_mcp::AgentMcpTool;
use agent_framework_hosting_mcp::rmcp::model::{CallToolResult, ErrorData};
use agent_framework_testkit::{FakeClient, Reply, in_time, say};
use serde_json::Value;

/// The person who calls, when a test does not say more.
pub fn ana() -> Owner {
    Owner::new("ana").unwrap()
}

/// The texts of the messages of each request to the model.
pub fn texts(client: &FakeClient) -> Vec<Vec<String>> {
    let requests = client.requests();
    let texts = |request: &ChatRequest| {
        let entries = request.messages.entries().iter();
        entries.map(|entry| entry.message.text()).collect()
    };
    requests.iter().map(texts).collect()
}

/// A model that says `response: ` and the last text, as often as somebody asks.
pub fn recording() -> FakeClient {
    let reply = Reply::decide(|request| {
        let last = request.messages.entries().last();
        let text = last.map(|entry| entry.message.text()).unwrap_or_default();
        say(format!("response: {text}"))
    });
    FakeClient::new(vec![reply; 64])
}

pub fn named(client: &FakeClient, name: &str) -> ChatAgentBuilder {
    ChatAgent::builder(client.clone()).name(name.to_owned())
}

pub fn arguments(json: &Value) -> Option<JsonMap> {
    json.as_object().cloned()
}

pub async fn call(
    tool: &AgentMcpTool,
    name: &str,
    json: &Value,
) -> Result<CallToolResult, ErrorData> {
    call_as(tool, &ana(), name, json).await
}

pub async fn call_as(
    tool: &AgentMcpTool,
    owner: &Owner,
    name: &str,
    json: &Value,
) -> Result<CallToolResult, ErrorData> {
    let stop = StopToken::new();
    in_time(tool.call_tool(owner, name, arguments(json), &stop)).await
}

/// The text of a result with one text.
pub fn text(result: &CallToolResult) -> &str {
    assert_eq!(result.content.len(), 1, "{result:?}");
    &result.content[0].as_text().unwrap().text
}

/// Remembers the calls.
#[derive(Default)]
pub struct Store {
    inner: MemorySessionStore,
    calls: Mutex<Vec<&'static str>>,
}

impl Store {
    pub fn new() -> Arc<Self> {
        Arc::default()
    }

    /// The names of the calls since the last question.
    pub fn take_calls(&self) -> Vec<&'static str> {
        std::mem::take(&mut *self.calls.lock().unwrap())
    }

    fn note(&self, name: &'static str) {
        self.calls.lock().unwrap().push(name);
    }
}

impl SessionStore for Store {
    fn load<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<Option<Session>>> {
        self.note("load");
        self.inner.load(key)
    }

    fn save<'a>(&'a self, key: &'a SessionKey, session: &'a Session) -> BoxFuture<'a, Result<()>> {
        self.note("save");
        self.inner.save(key, session)
    }

    fn delete<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<()>> {
        self.note("delete");
        self.inner.delete(key)
    }
}
