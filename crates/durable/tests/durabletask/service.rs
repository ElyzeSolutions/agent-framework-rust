//! Agents whose model service keeps the conversation, and a look at what they get.

use std::sync::{Arc, Mutex};

use agent_framework_agent::{ChatAgent, ChatAgentBuilder};
use agent_framework_core::types::{
    AgentResponse, ChatResponse, ContentKind, Error, ErrorKind, Message, Result,
};
use agent_framework_core::{
    AgentContext, BoxFuture, CallPurpose, ClientInfo, ContextProvider, FinishedTurn, HistoryStore,
    Middleware, MiddlewareFuture, Next, Session, Turn,
};
use agent_framework_durable::DurableAgent;
use agent_framework_testkit::{FakeClient, Reply, say};
use agent_framework_transport::ServiceError;
use serde_json::{Value, json};

use crate::host::Host;

/// Remembers the session and the input of each run.
#[derive(Clone, Default)]
pub struct Probe {
    pub sessions: Arc<Mutex<Vec<Session>>>,
    pub service_ids: Arc<Mutex<Vec<Option<Value>>>>,
    inputs: Arc<Mutex<Vec<Vec<Message>>>>,
}

impl Probe {
    /// The texts of the input of each run.
    pub fn inputs(&self) -> Vec<Vec<String>> {
        let inputs = self.inputs.lock().unwrap();
        inputs
            .iter()
            .map(|input| crate::history::texts(input))
            .collect()
    }

    pub fn session(&self) -> Session {
        self.sessions.lock().unwrap().last().unwrap().clone()
    }
}

impl ContextProvider for Probe {
    fn id(&self) -> &'static str {
        "probe"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        self.sessions.lock().unwrap().push(turn.session.clone());
        self.service_ids
            .lock()
            .unwrap()
            .push(turn.session.service_id());
        self.inputs.lock().unwrap().push(turn.input.clone());
        Box::pin(std::future::ready(Ok(())))
    }
}

/// A store of the program. It remembers each call.
#[derive(Clone)]
pub struct Store {
    name: &'static str,
    pub calls: Arc<Mutex<Vec<String>>>,
    pub saved: Arc<Mutex<Vec<Message>>>,
    /// Saves only the first message, and fails then.
    pub is_broken: Arc<Mutex<bool>>,
}

impl Store {
    pub fn new(name: &'static str) -> Self {
        Self {
            name,
            calls: Arc::default(),
            saved: Arc::default(),
            is_broken: Arc::default(),
        }
    }

    pub fn texts(&self) -> Vec<String> {
        crate::history::texts(&self.saved.lock().unwrap())
    }
}

impl HistoryStore for Store {
    fn id(&self) -> &str {
        self.name
    }

    fn load<'a>(&'a self, session: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("load {}", session.id()));
        let saved = self.saved.lock().unwrap().clone();
        Box::pin(std::future::ready(Ok(saved)))
    }

    fn save<'a>(
        &'a self,
        session: &'a Session,
        messages: &'a [Message],
    ) -> BoxFuture<'a, Result<()>> {
        self.calls
            .lock()
            .unwrap()
            .push(format!("save {}", session.id()));
        let is_broken = *self.is_broken.lock().unwrap();
        let count = if is_broken { 1 } else { messages.len() };
        self.saved
            .lock()
            .unwrap()
            .extend(messages.iter().take(count).cloned());
        let result = if is_broken {
            Err(Error::new(
                ErrorKind::Storage,
                "partial save failed after accepting the first input",
            ))
        } else {
            Ok(())
        };
        Box::pin(std::future::ready(result))
    }
}

/// The service does not know its own last answer yet.
pub fn missing_parent(text: &str) -> Error {
    coded(text, "previous_response_not_found")
}

pub fn coded(text: &str, code: &str) -> Error {
    let cause = ServiceError::default().with_code(Some(code.to_owned()));
    Error::new(ErrorKind::ChatClient, text).with_source(cause)
}

pub fn refuse(text: &str) -> Reply {
    Reply::Broken(Vec::new(), missing_parent(text))
}

/// An answer of a service that keeps the conversation under this id.
pub fn kept(text: &str, conversation: &str) -> ChatResponse {
    let mut answer = say(text);
    answer.conversation_id = Some(conversation.to_owned());
    answer
}

/// A model whose service keeps the conversation.
pub fn storing(client: FakeClient) -> FakeClient {
    client.with_info(ClientInfo {
        stores_by_default: true,
        ..ClientInfo::default()
    })
}

pub fn builder(client: &FakeClient) -> ChatAgentBuilder {
    ChatAgent::builder(client.clone()).name("review")
}

pub fn durable(builder: ChatAgentBuilder) -> DurableAgent {
    DurableAgent::new(Arc::new(builder.build().unwrap())).unwrap()
}

/// The entity of a conversation that the service knows as `S0`.
pub fn host(agent: DurableAgent) -> Host {
    let mut state = crate::state::empty("2.0.0");
    state["data"]["session"] = session(json!("S0"));
    Host::of(agent, "thread").with_state(&state)
}

pub fn session(service_id: Value) -> Value {
    let mut session = json!({
        "type": "session", "session_id": "@dafx-review@thread",
        "state": {"untouched": {"marker": [false, 0]}},
    });
    session["service_session_id"] = service_id;
    session
}

pub fn saved_session(host: &Host) -> Value {
    host.raw()["data"]["session"].clone()
}

/// A request with these messages. The text of each message is its id, too.
pub fn request(turn: &str, ids: &[&str]) -> Value {
    let messages = ids.iter().map(|id| {
        let mut message = Message::user(*id);
        message.message_id = Some((*id).to_owned());
        json!(message)
    });
    let messages: Vec<Value> = messages.collect();
    let names: Vec<String> = ids.iter().map(|id| format!("occ-{id}")).collect();
    json!({
        "message": "contextMessages are authoritative",
        "correlationId": turn,
        "contextMessages": messages,
        "contextMessageIds": names,
    })
}

/// The ids of the messages that the conversation took. A caller can send each other one again.
pub fn taken(host: &Host) -> Vec<String> {
    let notes = host.raw()["data"]["pythonIngestion"]["messages"].clone();
    let notes = notes.as_object().cloned().unwrap_or_default();
    let mut names: Vec<_> = notes.into_iter().map(|(name, _)| name).collect();
    names.sort();
    names
}

/// The codes of the errors in an answer.
pub fn codes(answer: &AgentResponse) -> Vec<String> {
    let contents = answer.messages.iter().flat_map(|message| &message.contents);
    let codes = contents.filter_map(|content| match &content.kind {
        ContentKind::Error(error) => error.error_code.clone(),
        _ => None,
    });
    codes.collect()
}

/// The turn failed, and the state says so.
pub fn check_failed(host: &Host, turn: &str, answer: &AgentResponse, code: &str, text: &str) {
    assert_eq!(answer.additional_properties["durable_status"], "error");
    assert!(answer.text().contains(text), "{}", answer.text());
    assert_eq!(codes(answer), [code]);
    assert_eq!(host.writes, 1);
    let data = &host.raw()["data"];
    assert_eq!(data["completionReceipts"][turn]["outcome"], "failed");
    assert_eq!(data["terminalResults"][turn]["outcome"], "failed");
}

/// Lets only the message "B" through.
pub struct OnlyB;

impl Middleware<AgentContext> for OnlyB {
    fn handle<'a>(
        &'a self,
        run: &'a mut AgentContext,
        next: Next<'a, AgentContext>,
    ) -> MiddlewareFuture<'a, AgentContext> {
        run.request.input.retain(|message| message.text() == "B");
        Box::pin(async move { next.run(run).await })
    }
}

/// Counts its calls in the session, and remembers what it found there.
#[derive(Clone, Default)]
pub struct Control {
    pub loaded: Arc<Mutex<Vec<Value>>>,
}

impl Control {
    fn count(session: &Session, name: &str) -> Result<Value> {
        session.update::<Value, _>("control", |counts| {
            let before = counts.clone();
            let count = counts[name].as_i64().unwrap_or(0) + 1;
            counts[name] = count.into();
            before
        })
    }

    pub fn loaded(&self) -> Vec<Value> {
        self.loaded.lock().unwrap().clone()
    }
}

impl ContextProvider for Control {
    fn id(&self) -> &'static str {
        "control"
    }

    fn before_run<'a>(&'a self, turn: &'a mut Turn) -> BoxFuture<'a, Result<()>> {
        let before = Self::count(&turn.session, "before_runs");
        Box::pin(async {
            self.loaded.lock().unwrap().push(before?);
            Ok(())
        })
    }

    fn after_run<'a>(&'a self, turn: &'a FinishedTurn) -> BoxFuture<'a, Result<()>> {
        let counted = Self::count(&turn.session, "after_runs");
        Box::pin(async { counted.map(|_| ()) })
    }
}

/// The entity `thread` with these values in its session.
pub fn with_values(agent: DurableAgent, values: Value) -> Host {
    let mut state = crate::state::empty("2.0.0");
    let mut saved = session(json!({"remote": {"ids": ["saved"]}}));
    saved["state"] = values;
    state["data"]["session"] = saved;
    Host::of(agent, "thread").with_state(&state)
}

/// How many times the model had a turn. After a failure the service also gets the results of the tools, in a request of its own.
pub fn turns(client: &FakeClient) -> usize {
    let requests = client.requests().into_iter();
    requests
        .filter(|request| request.call.purpose != CallPurpose::Settlement)
        .count()
}
