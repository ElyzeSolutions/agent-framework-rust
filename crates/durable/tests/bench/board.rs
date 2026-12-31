//! A scheduler that only shows prepared states and remembers what a client sends.

use std::collections::{HashMap, VecDeque};
use std::sync::{Arc, Mutex};

use agent_framework_core::BoxFuture;
use agent_framework_core::types::Result;
use agent_framework_durable::backend::{
    Backend, EntitySignal, OrchestrationInfo, RunPhase, RunStart,
};
use agent_framework_durable::durabletask::EntityId;
use serde_json::{Value, json};

/// A copy shows the same states.
#[derive(Clone, Default)]
pub struct Board(Arc<Mutex<Cards>>);

#[derive(Default)]
struct Cards {
    /// Each look takes the first one. The last one stays.
    states: HashMap<String, VecDeque<OrchestrationInfo>>,
    looks: usize,
    started: Vec<RunStart>,
    raised: Vec<(String, String, Value)>,
    ended: Vec<String>,
}

/// A state of a run of the workflow `orders`.
pub fn state(id: &str, phase: RunPhase, status: Value) -> OrchestrationInfo {
    let mut state = OrchestrationInfo::new(id, "dafx-orders", phase);
    state.status = Some(status);
    state
}

impl Board {
    /// Shows these states for their instances, one after the other.
    pub fn showing(states: impl IntoIterator<Item = OrchestrationInfo>) -> Self {
        let board = Self::default();
        for state in states {
            let mut cards = board.0.lock().unwrap();
            cards
                .states
                .entry(state.id.clone())
                .or_default()
                .push_back(state);
        }
        board
    }

    /// A run that goes on and has this status.
    pub fn running(status: Value) -> Self {
        Self::showing([state("instance-1", RunPhase::Running, status)])
    }

    /// The runs of these instances. The first one has no other above it, and each next one belongs to the one that it names.
    pub fn family(members: impl IntoIterator<Item = (String, Option<String>, Value)>) -> Self {
        Self::showing(members.into_iter().map(|(id, parent, status)| {
            let mut state = state(&id, RunPhase::Running, status);
            state.parent = parent;
            state
        }))
    }

    pub fn looks(&self) -> usize {
        self.0.lock().unwrap().looks
    }

    pub fn started(&self) -> Vec<RunStart> {
        self.0.lock().unwrap().started.clone()
    }

    /// Each answer: the instance, the event and the data.
    pub fn raised(&self) -> Vec<(String, String, Value)> {
        self.0.lock().unwrap().raised.clone()
    }

    pub fn ended(&self) -> Vec<String> {
        self.0.lock().unwrap().ended.clone()
    }
}

/// An open request as the status has it.
pub fn open(request: &str, executor: &str) -> Value {
    json!({
        "type": "request_info",
        "request_id": request,
        "source_executor_id": executor,
        "data": {"type": "string", "value": "approve?"},
        "response_type": "string",
    })
}

fn ready<T: Send + 'static>(value: T) -> BoxFuture<'static, Result<T>> {
    Box::pin(std::future::ready(Ok(value)))
}

impl Backend for Board {
    fn signal(&self, _: EntitySignal) -> BoxFuture<'_, Result<()>> {
        unreachable!("a client of a workflow sends no signals")
    }

    fn entity<'a>(&'a self, _: &'a EntityId) -> BoxFuture<'a, Result<Option<String>>> {
        unreachable!("a client of a workflow reads no entity")
    }

    fn start(&self, start: RunStart) -> BoxFuture<'_, Result<()>> {
        self.0.lock().unwrap().started.push(start);
        ready(())
    }

    fn run<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<Option<OrchestrationInfo>>> {
        let mut cards = self.0.lock().unwrap();
        cards.looks += 1;
        let states = cards.states.get_mut(id);
        ready(states.and_then(|states| {
            if states.len() > 1 {
                states.pop_front()
            } else {
                states.front().cloned()
            }
        }))
    }

    fn raise<'a>(
        &'a self,
        id: &'a str,
        event: &'a str,
        input: Option<Value>,
    ) -> BoxFuture<'a, Result<()>> {
        let raised = (id.to_owned(), event.to_owned(), input.unwrap_or_default());
        self.0.lock().unwrap().raised.push(raised);
        ready(())
    }

    fn terminate<'a>(&'a self, id: &'a str) -> BoxFuture<'a, Result<()>> {
        self.0.lock().unwrap().ended.push(id.to_owned());
        ready(())
    }

    fn purge<'a>(&'a self, _: &'a str) -> BoxFuture<'a, Result<bool>> {
        unreachable!("a client of a workflow removes nothing")
    }
}
