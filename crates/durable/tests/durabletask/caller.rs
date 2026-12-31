//! A scheduler that only the caller sees: it keeps the signals and gives the states of a list.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_core::types::{AgentResponse, ContentKind, Error, ErrorKind, Result};
use agent_framework_durable::backend::{EntitySignal, OrchestrationInfo, RunStart};
use agent_framework_durable::durabletask::EntityId;
use agent_framework_durable::{Backend, DurableClient, DurableRunRequest, Polling, RemoteAgent};
use serde_json::{Value, json};

/// The error of a scheduler that cannot be reached.
pub fn offline() -> Error {
    Error::new(ErrorKind::Integration, "the scheduler is not there")
}

#[derive(Default)]
struct Desk {
    signals: Vec<EntitySignal>,
    states: VecDeque<Result<Option<String>>>,
    reads: Vec<EntityId>,
}

/// After the end of the list there is no state.
#[derive(Clone, Default)]
pub struct Counter(Arc<Mutex<Desk>>);

impl Counter {
    pub fn new(states: impl IntoIterator<Item = Result<Option<String>>>) -> Self {
        let desk = Self::default();
        desk.0.lock().unwrap().states.extend(states);
        desk
    }

    pub fn signals(&self) -> Vec<EntitySignal> {
        self.0.lock().unwrap().signals.clone()
    }

    /// The only request.
    pub fn request(&self) -> DurableRunRequest {
        let signals = self.signals();
        assert_eq!(signals.len(), 1);
        DurableRunRequest::from_json(signals[0].input.clone().unwrap()).unwrap()
    }

    pub fn reads(&self) -> Vec<EntityId> {
        self.0.lock().unwrap().reads.clone()
    }

    pub fn client(&self) -> DurableClient {
        DurableClient::new(self.clone())
    }

    /// An agent whose caller looks this many times, with a quarter of a second between two reads.
    pub fn agent(&self, name: &str, reads: u32) -> RemoteAgent {
        let polling = Polling::every(Duration::from_millis(250), reads);
        self.client().with_polling(polling).agent(name).unwrap()
    }
}

fn unused<T>() -> BoxFuture<'static, Result<T>> {
    panic!("a caller of an agent needs no orchestration")
}

impl Backend for Counter {
    fn signal(&self, signal: EntitySignal) -> BoxFuture<'_, Result<()>> {
        self.0.lock().unwrap().signals.push(signal);
        Box::pin(async { Ok(()) })
    }

    fn entity<'a>(&'a self, entity: &'a EntityId) -> BoxFuture<'a, Result<Option<String>>> {
        let mut desk = self.0.lock().unwrap();
        desk.reads.push(entity.clone());
        let state = desk.states.pop_front().unwrap_or(Ok(None));
        Box::pin(async { state })
    }

    fn start(&self, _: RunStart) -> BoxFuture<'_, Result<()>> {
        unused()
    }

    fn run<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<Option<OrchestrationInfo>>> {
        unused()
    }

    fn raise<'a>(&'a self, _: &'a str, _: &'a str, _: Option<Value>) -> BoxFuture<'a, Result<()>> {
        unused()
    }

    fn terminate<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<()>> {
        unused()
    }

    fn purge<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<bool>> {
        unused()
    }
}

/// The codes of the errors in an answer, with their texts.
pub fn errors(answer: &AgentResponse) -> Vec<(String, String)> {
    let contents = answer.messages.iter().flat_map(|message| &message.contents);
    contents
        .filter_map(|content| match &content.kind {
            ContentKind::Error(error) => {
                assert_eq!(error.error_details, None);
                let text = |text: &Option<String>| text.clone().unwrap_or_default();
                Some((text(&error.error_code), text(&error.message)))
            }
            _ => None,
        })
        .collect()
}

/// The entity gives this JSON back to an orchestration.
pub fn plain_answer(texts: &[&str]) -> Value {
    let message = |text: &&str| json!({"type": "message", "role": "assistant", "contents": [{"type": "text", "text": text}]});
    json!({
        "type": "agent_response",
        "messages": texts.iter().map(message).collect::<Vec<_>>(),
        "created_at": "2025-12-30T10:00:00Z",
    })
}
