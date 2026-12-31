//! `ContextProvider`: does before and after a run what a test says.

use std::sync::Arc;

use agent_framework_ag_ui::{AgUiAgent, AgUiOptions, Endpoint, SnapshotStore};
use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Content, Message, Result, Role};
use agent_framework_core::{BoxFuture, ContextProvider, FinishedTurn, Session, Turn};
use agent_framework_testkit::{FakeClient, Reply};
use serde_json::{Value, json};

use super::endpoint::{ask_endpoint, open_to};
use super::flow::{each, of_type};
use super::run::says;

type Before = dyn Fn(&mut Turn) + Send + Sync;
type After = dyn Fn(&Session) + Send + Sync;

#[derive(Clone)]
pub struct Provider {
    id: &'static str,
    before: Arc<Before>,
    after: Arc<After>,
}

impl Provider {
    pub fn new(id: &'static str) -> Self {
        Self {
            id,
            before: Arc::new(|_| ()),
            after: Arc::new(|_| ()),
        }
    }

    pub fn before(mut self, before: impl Fn(&mut Turn) + Send + Sync + 'static) -> Self {
        self.before = Arc::new(before);
        self
    }

    /// Adds a system message with this text.
    pub fn tells(self, text: impl Fn(&Session) -> String + Send + Sync + 'static) -> Self {
        let id = self.id;
        self.before(move |turn| {
            let text = text(&turn.session);
            turn.add_messages(id, [Message::new(Role::SYSTEM, vec![Content::text(text)])]);
        })
    }

    pub fn after(mut self, after: impl Fn(&Session) + Send + Sync + 'static) -> Self {
        self.after = Arc::new(after);
        self
    }

    /// `CountingProvider`: tells how many runs ended before.
    pub fn counting() -> Self {
        let count = |session: &Session| {
            let state = session.get::<Value>("counter").unwrap();
            state.map_or(0, |state| state["count"].as_u64().unwrap())
        };
        Self::new("counter")
            .tells(move |session| format!("count={}", count(session)))
            .after(move |session| session.set("counter", json!({"count": count(session) + 1})))
    }

    /// An agent with this provider. Its model repeats what the provider tells.
    pub fn agent(self) -> ChatAgent {
        self.agent_with(&FakeClient::new((0..8).map(|_| repeats())))
    }

    pub fn agent_with(self, client: &FakeClient) -> ChatAgent {
        let agent = ChatAgent::builder(client.clone())
            .name("test")
            .provider(self);
        agent.build().expect("an agent")
    }
}

/// The model says the text of the first system message.
pub fn repeats() -> Reply {
    Reply::decide(|request| {
        let mut messages = request.messages.visible();
        let told = messages.find(|message| message.role == Role::SYSTEM);
        says(&told.expect("a provider tells something").text())
    })
}

impl ContextProvider for Provider {
    fn id(&self) -> &str {
        self.id
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        (self.before)(turn);
        Box::pin(std::future::ready(Ok(())))
    }

    fn after_run<'a>(&'a self, turn: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        (self.after)(&turn.session);
        Box::pin(std::future::ready(Ok(())))
    }
}

/// An endpoint for the scope `tenant-a` that keeps conversations.
pub fn keeps(agent: ChatAgent, store: impl SnapshotStore + 'static) -> Endpoint {
    keeps_with(agent, AgUiOptions::new().snapshots(store))
}

pub fn keeps_with(agent: ChatAgent, options: AgUiOptions) -> Endpoint {
    let endpoint = open_to(AgUiAgent::with_options(agent, options), "tenant-a");
    endpoint.keepalive(None).build().expect("an endpoint")
}

/// The parts of the text that a request gives.
pub async fn deltas(endpoint: &Endpoint, input: &Value) -> Value {
    let events = ask_endpoint(endpoint, input).await;
    each(&of_type(&events, "TEXT_MESSAGE_CONTENT"), "delta")
}
