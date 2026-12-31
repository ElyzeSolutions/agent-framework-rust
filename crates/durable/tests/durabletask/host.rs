//! An agent entity in a test: the state is in a variable, and each operation goes to the agent directly.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{AgentResponse, AgentResponseUpdate, Error, Message, Result};
use agent_framework_core::{Agent, AgentInfo, AgentStream, RunRequest};
use agent_framework_durable::backend::EntitySignal;
use agent_framework_durable::durabletask::EntityId;
use agent_framework_durable::worker::{EntityCall, EntityHandler, Fault, StateWrite};
use agent_framework_durable::{DurableAgent, HistoryMode, SessionState};
use agent_framework_testkit::{FakeClient, in_time};
use serde_json::{Value, json};

/// The entity of one conversation. All it knows after an operation is the saved text, as after a restart.
pub struct Host {
    pub agent: DurableAgent,
    pub entity: EntityId,
    pub saved: Option<String>,
    pub writes: usize,
    pub signals: Vec<EntitySignal>,
}

impl Host {
    pub fn new(agent: DurableAgent) -> Self {
        Self::of(agent, "test-session")
    }

    pub fn of(agent: DurableAgent, session: &str) -> Self {
        let name = format!("dafx-{}", agent.name());
        Self {
            agent,
            entity: EntityId::new(&name, session).unwrap(),
            saved: None,
            writes: 0,
            signals: Vec::new(),
        }
    }

    pub fn with_state(mut self, state: &Value) -> Self {
        self.saved = Some(state.to_string());
        self
    }

    pub async fn call(&mut self, operation: &str, input: Option<Value>) -> Result<Option<Value>> {
        let mut call = EntityCall::new(self.entity.clone(), operation, input);
        call.state.clone_from(&self.saved);
        let reply = in_time(self.agent.call(call)).await;
        let reply = reply.map_err(|fault| match fault {
            Fault::Failed(error) => error,
            Fault::Redeliver => panic!("nobody stopped the worker"),
        })?;
        match reply.state {
            StateWrite::Keep => {}
            StateWrite::Replace(text) => {
                self.saved = Some(text);
                self.writes += 1;
            }
            StateWrite::Delete => {
                self.saved = None;
                self.writes += 1;
            }
        }
        self.signals.extend(reply.signals);
        Ok(reply.result)
    }

    pub async fn run(&mut self, request: Value) -> AgentResponse {
        let answer = self.call("run", Some(request)).await.unwrap();
        serde_json::from_value(answer.unwrap()).unwrap()
    }

    /// A turn that must not start.
    pub async fn refuse(&mut self, request: Value) -> Error {
        let before = self.saved.clone();
        let error = self.call("run", Some(request)).await.unwrap_err();
        assert_eq!(self.saved, before);
        error
    }

    pub async fn say(&mut self, text: &str, turn: &str) -> AgentResponse {
        self.run(json!({"message": text, "correlationId": turn}))
            .await
    }

    pub async fn reset(&mut self) {
        self.call("reset", None).await.unwrap();
    }

    pub fn state(&self) -> SessionState {
        crate::state::read(&self.raw())
    }

    pub fn raw(&self) -> Value {
        let empty = || crate::state::empty("2.0.0");
        let saved = self.saved.as_deref();
        saved.map_or_else(empty, |text| serde_json::from_str(text).unwrap())
    }

    /// The role and the text of each saved message.
    pub fn talk(&self) -> Vec<(String, String)> {
        let state = self.state();
        let messages = state.entries().flat_map(|entry| {
            let messages = entry.messages().unwrap();
            messages.into_iter()
        });
        messages
            .map(|message| (message.role.as_str().to_owned(), message.text()))
            .collect()
    }

    /// The saved text of an answer.
    pub fn result_text(&self, turn: &str) -> Value {
        let result = &self.raw()["data"]["terminalResults"][turn];
        let messages = result["response"]["messages"].as_array().unwrap();
        messages.last().unwrap()["contents"][0]["text"].clone()
    }
}

/// An agent of a program, without a memory. It gives prepared answers.
#[derive(Clone)]
pub struct Plain {
    info: AgentInfo,
    answers: Arc<Mutex<VecDeque<Result<AgentResponse>>>>,
    updates: Vec<AgentResponseUpdate>,
    pub requests: Arc<Mutex<Vec<RunRequest>>>,
}

impl Plain {
    pub fn new(answers: impl IntoIterator<Item = Result<AgentResponse>>) -> Self {
        Self {
            info: AgentInfo {
                name: Some("review".into()),
                ..AgentInfo::default()
            },
            answers: Arc::new(Mutex::new(answers.into_iter().collect())),
            updates: Vec::new(),
            requests: Arc::default(),
        }
    }

    /// Always this answer.
    pub fn say(text: &str) -> Self {
        Self::new(std::iter::repeat_n(Ok(crate::history::answer(text)), 10))
    }

    pub fn streaming(mut self, updates: Vec<AgentResponseUpdate>) -> Self {
        self.updates = updates;
        self
    }

    pub fn named(mut self, name: &str) -> Self {
        self.info.name = Some(name.into());
        self
    }

    pub fn without_name(mut self) -> Self {
        self.info.name = None;
        self
    }

    /// The messages of the last run.
    pub fn last_input(&self) -> Vec<Message> {
        self.requests.lock().unwrap().last().unwrap().input.clone()
    }

    pub fn durable(&self) -> DurableAgent {
        let agent = DurableAgent::new(Arc::new(self.clone())).unwrap();
        agent.with_history(HistoryMode::Replay)
    }
}

impl Agent for Plain {
    fn info(&self) -> &AgentInfo {
        &self.info
    }

    fn respond(&self, request: RunRequest) -> AgentStream {
        self.requests.lock().unwrap().push(request);
        let answer = self.answers.lock().unwrap().pop_front();
        let updates = self.updates.clone();
        AgentStream::generate(|out| async move {
            for update in updates {
                out.send(update).await;
            }
            answer.expect("a test prepares each answer")
        })
    }
}

/// An agent of the framework, with its messages in the session.
pub fn chat(client: &FakeClient) -> DurableAgent {
    let agent = ChatAgent::builder(client.clone()).name("review");
    DurableAgent::new(Arc::new(agent.build().unwrap())).unwrap()
}
