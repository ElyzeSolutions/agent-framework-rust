//! The state of the script while a scenario runs.

use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};

use super::http::Request;
use super::mcp;
use crate::answer::Answer;
use crate::outcome::RequestRecord;
use crate::scenario::{McpServer, Scenario};

/// The headers that a comparison needs.
const RECORDED_HEADERS: [&str; 3] = ["accept", "authorization", "content-type"];

/// The answers of each turn.
#[derive(Debug, Clone, Default)]
pub struct Script {
    turns: Vec<Vec<Answer>>,
    mcp: Vec<McpServer>,
}

impl Script {
    /// The script of a scenario.
    #[must_use]
    pub fn of(scenario: &Scenario) -> Self {
        let agents = scenario
            .workflow
            .iter()
            .flat_map(|workflow| &workflow.agents);
        let agents = agents.chain([&scenario.agent]);
        Self {
            mcp: agents.flat_map(|agent| agent.mcp.clone()).collect(),
            turns: scenario
                .turns
                .iter()
                .map(|turn| turn.model.clone())
                .collect(),
        }
    }
}

/// An answer that belongs to a request.
#[derive(Debug)]
pub(super) struct Played {
    pub(super) answer: Answer,
    /// The number of the answer, counted from 1 over all turns.
    pub(super) number: usize,
    turn: usize,
    request: usize,
}

/// The state that all connections share.
#[derive(Debug, Clone)]
pub(super) struct Shared(Arc<Inner>);

#[derive(Debug, Default)]
struct Inner {
    state: Mutex<State>,
    /// Wakes up [`Shared::finish`] when an answer has ended.
    ended: Condvar,
}

#[derive(Debug, Default)]
struct State {
    script: Script,
    turn: usize,
    answered: usize,
    /// Answers that a connection still plays.
    playing: usize,
    requests: Vec<Vec<RequestRecord>>,
    /// The calls that reached an MCP server in each turn.
    mcp: Vec<Vec<Value>>,
    problems: Vec<String>,
}

impl Shared {
    pub(super) fn new(script: Script) -> Self {
        let requests = script.turns.iter().map(|_| Vec::new()).collect();
        let mcp = script.turns.iter().map(|_| Vec::new()).collect();
        let state = Mutex::new(State {
            script,
            requests,
            mcp,
            ..State::default()
        });
        Self(Arc::new(Inner {
            state,
            ended: Condvar::new(),
        }))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        // A panic in one connection leaves a state that is still good to read.
        self.0.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn begin_turn(&self, turn: usize) {
        self.state().turn = turn;
    }

    pub(super) fn report(&self, problem: String) {
        self.state().problems.push(problem);
    }

    /// Answers a message to an MCP server and records it when it is a call.
    pub(super) fn answer_mcp(&self, name: &str, request: &Request) -> (u16, Value) {
        let mut state = self.state();
        let Some(server) = state.script.mcp.iter().find(|server| server.name == name) else {
            state
                .problems
                .push(format!("the scenario has no MCP server {name}"));
            return (404, json!({}));
        };
        if request.method != "POST" {
            // The server has nothing to say by itself, and it keeps no session.
            return (405, json!({}));
        }
        let (answer, call) = (
            mcp::answer(server, &request.body),
            mcp::record(server, &request.body),
        );
        let turn = state.turn;
        if let (Some(call), Some(calls)) = (call, state.mcp.get_mut(turn)) {
            calls.push(call);
        }
        answer
    }

    pub(super) fn mcp_calls(&self) -> Vec<Vec<Value>> {
        self.state().mcp.clone()
    }

    /// Records the request and takes the next answer of the turn.
    pub(super) fn next_answer(&self, request: &Request) -> Option<Played> {
        let mut state = self.state();
        let turn = state.turn;
        let headers = RECORDED_HEADERS.iter().filter_map(|name| {
            let value = request.headers.get(*name)?;
            Some(((*name).to_owned(), value.clone()))
        });
        let record = RequestRecord {
            method: request.method.clone(),
            path: request.path.clone(),
            headers: headers.collect(),
            body: request.body.clone(),
            client_closed: false,
        };
        let Some(requests) = state.requests.get_mut(turn) else {
            let problem = format!("a request came in turn {turn}, and the script has no such turn");
            state.problems.push(problem);
            return None;
        };
        requests.push(record);
        let position = requests.len() - 1;
        let answers = state.script.turns.get(turn)?;
        let answer = answers.get(position).cloned();
        let count = answers.len();
        if answer.is_none() {
            state.problems.push(format!(
                "turn {turn} sent request {}, the script has {count} answers",
                position + 1
            ));
        }
        let answer = answer?;
        state.answered += 1;
        state.playing += 1;
        Some(Played {
            answer,
            number: state.answered,
            turn,
            request: position,
        })
    }

    pub(super) fn client_closed(&self, played: &Played) {
        let mut state = self.state();
        if let Some(request) = state
            .requests
            .get_mut(played.turn)
            .and_then(|turn| turn.get_mut(played.request))
        {
            request.client_closed = true;
        }
    }

    /// The connection has nothing more to say about its answer.
    pub(super) fn ended(&self) {
        self.state().playing -= 1;
        self.0.ended.notify_all();
    }

    /// Waits for the open answers, because a connection can still learn that the client is gone.
    pub(super) fn finish(&self, limit: Duration) -> (Vec<Vec<RequestRecord>>, Vec<String>) {
        let state = self.state();
        let waited = self
            .0
            .ended
            .wait_timeout_while(state, limit, |state| state.playing > 0);
        let (mut state, _) = waited.unwrap_or_else(PoisonError::into_inner);
        let mut problems = std::mem::take(&mut state.problems);
        for (turn, (answers, requests)) in
            state.script.turns.iter().zip(&state.requests).enumerate()
        {
            if requests.len() < answers.len() {
                let (sent, planned) = (requests.len(), answers.len());
                problems.push(format!(
                    "turn {turn} sent {sent} requests, the script has {planned} answers"
                ));
            }
        }
        (std::mem::take(&mut state.requests), problems)
    }
}
