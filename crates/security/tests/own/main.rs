//! Tests of rules that no test of Python has: what a session remembers, and what a stranger tries.
#![cfg(test)]

mod continues;
mod host_tools;
mod inner_agents;
mod labeler;
mod lost_labels;
mod persons;
mod replayed;
mod screen;
#[path = "../core/server.rs"]
#[expect(dead_code, reason = "the tests of the other folder use the rest of it")]
mod server;
mod server_labels;
mod stopped_runs;
mod summaries;
mod turns;

use std::sync::{Arc, Mutex};

use agent_framework_agent::{ChatAgent, ChatAgentBuilder};
use agent_framework_core::types::{AgentResponse, Content, JsonMap, Message, Result};
use agent_framework_core::{AgentExt, IntoMessages, Session, Tool};
use agent_framework_security::{Confidentiality, Integrity, Label, SecureAgent};
use agent_framework_testkit::{FakeClient, answer, in_time, reloaded};
use serde_json::{Value, json};

/// An agent with security and one session.
struct Talk {
    client: FakeClient,
    secure: Arc<SecureAgent>,
    session: Session,
    agent: ChatAgentBuilder,
}

impl Talk {
    fn new(client: FakeClient) -> Self {
        Self::with(client, SecureAgent::default())
    }

    fn with(client: FakeClient, secure: SecureAgent) -> Self {
        let secure = Arc::new(secure);
        let agent = ChatAgent::builder(client.clone());
        Self {
            agent: agent.shared_provider(Arc::clone(&secure) as _),
            client,
            secure,
            session: Session::new(),
        }
    }

    fn build(mut self, change: impl FnOnce(ChatAgentBuilder) -> ChatAgentBuilder) -> Self {
        self.agent = change(self.agent);
        self
    }

    fn tool(self, tool: &Tool) -> Self {
        let tool = tool.clone();
        self.build(|agent| agent.tools(tool))
    }

    /// Another process goes on with the saved session.
    fn restart(&mut self) {
        self.session = reloaded(&self.session);
    }

    async fn try_say(&self, input: impl IntoMessages) -> Result<AgentResponse> {
        let agent = self.agent.clone().build()?;
        in_time(agent.run(input).session(&self.session)).await
    }

    async fn say(&self, input: impl IntoMessages) -> AgentResponse {
        self.try_say(input).await.unwrap()
    }

    fn label(&self) -> Label {
        self.secure.scope(&self.session).context_label().unwrap()
    }

    fn fold(&self, message: Message) -> Label {
        self.secure.fold(&self.session, &[message]).unwrap()
    }
}

/// The label of a text that a stranger can have written.
fn strict() -> Label {
    Label::new(Integrity::Untrusted, Confidentiality::Private)
}

fn map(value: Value) -> JsonMap {
    match value {
        Value::Object(map) => map,
        other => panic!("not an object: {other}"),
    }
}

/// The arguments of each call of a tool.
type Seen = Arc<Mutex<Vec<JsonMap>>>;

/// A tool with this policy. It remembers its arguments.
fn tool(name: &str, policy: Value, text: &'static str) -> (Tool, Seen) {
    let seen = Seen::default();
    let calls = Arc::clone(&seen);
    let schema = json!({"type": "object"});
    let tool = Tool::with_schema(name, "", schema, move |arguments: JsonMap, _| {
        calls.lock().unwrap().push(arguments);
        std::future::ready(text)
    });
    let tool = tool.change(|spec| spec.additional_properties = map(policy));
    (tool, seen)
}

/// A tool of the program that takes only trusted and public calls.
fn protected() -> (Tool, Seen) {
    let policy = json!({"source_integrity": "trusted", "max_allowed_confidentiality": "public"});
    tool("protected", policy, "done")
}

/// The model calls a tool.
fn calls(name: &str, arguments: Value) -> agent_framework_core::types::ChatResponse {
    answer(vec![Content::function_call("call-1", name, map(arguments))])
}
