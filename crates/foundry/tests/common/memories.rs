//! Memory stores without a service.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use agent_framework_core::types::{AgentResponse, Message};
use agent_framework_core::{AgentInfo, ContextProvider as _, FinishedTurn, Session, Turn, Values};
use agent_framework_foundry::{FoundryMemory, FoundryMemoryBuilder, FoundryProject};
use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use http::{HeaderMap, StatusCode};
use serde_json::{Value, json};

use crate::requests::run;

/// A memory store that gives one answer after the other, and after the last one an empty object.
#[derive(Clone, Default)]
pub struct Store {
    answers: Arc<Mutex<VecDeque<(StatusCode, Value)>>>,
    seen: Arc<Mutex<Vec<TransportRequest>>>,
}

impl Store {
    pub fn new(answers: impl IntoIterator<Item = Value>) -> Self {
        let answers = answers.into_iter().map(|answer| (StatusCode::OK, answer));
        Self::with(answers)
    }

    pub fn with(answers: impl IntoIterator<Item = (StatusCode, Value)>) -> Self {
        Self {
            answers: Arc::new(Mutex::new(answers.into_iter().collect())),
            seen: Arc::default(),
        }
    }

    /// Refuses each request.
    pub fn broken() -> Self {
        let error = json!({"error": {"code": "server_error", "message": "API error for user_123"}});
        let error = (StatusCode::INTERNAL_SERVER_ERROR, error);
        Self::with(std::iter::repeat_n(error, 9))
    }

    pub fn requests(&self) -> Vec<TransportRequest> {
        self.seen.lock().unwrap().clone()
    }

    /// The bodies of all requests to this action, for example `search_memories`.
    pub fn bodies(&self, action: &str) -> Vec<Value> {
        let end = format!(":{action}?api-version=v1");
        let requests = self.requests().into_iter();
        let requests = requests.filter(|it| it.path.ends_with(&end));
        requests
            .map(|it| serde_json::from_slice(&it.body).unwrap())
            .collect()
    }

    pub fn builder(&self) -> FoundryMemoryBuilder {
        let project = FoundryProject::from_transport(self.clone());
        let builder = FoundryMemory::builder().project(project);
        builder.store("test_store").scope("user_123")
    }

    pub fn memory(&self) -> FoundryMemory {
        self.builder().build().unwrap()
    }
}

impl Transport for Store {
    fn send(
        &self,
        request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        self.seen.lock().unwrap().push(request);
        let answer = self.answers.lock().unwrap().pop_front();
        let (status, body) = answer.unwrap_or((StatusCode::OK, json!({})));
        let body = Body::full(body.to_string());
        let answer = TransportResponse::new(status, HeaderMap::new(), body);
        Box::pin(async { Ok(answer) })
    }
}

/// The answer of a search.
pub fn found(id: &str, memories: &[&str]) -> Value {
    let memories = memories.iter();
    let memories = memories.map(|text| json!({"memory_item": {"content": text}}));
    json!({"search_id": id, "memories": memories.collect::<Vec<_>>()})
}

/// What the memory does before a run with this input.
pub fn before(memory: &FoundryMemory, session: &Session, input: Vec<Message>) -> Turn {
    let mut turn = Turn::default();
    turn.session = session.clone();
    turn.input = input;
    run(memory.before_run(&mut turn)).unwrap();
    turn
}

/// The texts of the messages that the memory added.
pub fn added(turn: &Turn) -> Vec<String> {
    let messages = turn.context().iter().flat_map(|(_, messages)| messages);
    messages.map(Message::text).collect()
}

/// What the memory does after a run.
pub fn after(memory: &FoundryMemory, session: &Session, input: Vec<Message>, answer: Vec<Message>) {
    let turn = FinishedTurn {
        agent: AgentInfo::default(),
        session: session.clone(),
        values: Values::new(),
        context: Vec::new(),
        input,
        answer: AgentResponse {
            messages: answer,
            ..AgentResponse::default()
        },
    };
    run(memory.after_run(&turn)).unwrap();
}

/// What the session keeps for the memory.
pub fn state(session: &Session) -> Value {
    session
        .get(FoundryMemory::DEFAULT_ID)
        .unwrap()
        .unwrap_or_default()
}
