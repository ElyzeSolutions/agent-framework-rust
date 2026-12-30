//! The state of the script while a scenario runs.

use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use super::http::Request;
use crate::answer::Answer;
use crate::outcome::RequestRecord;
use crate::scenario::Scenario;

/// The headers that a comparison needs.
const RECORDED_HEADERS: [&str; 3] = ["accept", "authorization", "content-type"];

/// The answers of each turn.
#[derive(Debug, Clone, Default)]
pub struct Script {
    turns: Vec<Vec<Answer>>,
}

impl Script {
    /// The script of a scenario.
    #[must_use]
    pub fn of(scenario: &Scenario) -> Self {
        Self {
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
pub(super) struct Shared(Arc<Mutex<State>>);

#[derive(Debug, Default)]
struct State {
    script: Script,
    turn: usize,
    answered: usize,
    requests: Vec<Vec<RequestRecord>>,
    problems: Vec<String>,
}

impl Shared {
    pub(super) fn new(script: Script) -> Self {
        let requests = script.turns.iter().map(|_| Vec::new()).collect();
        Self(Arc::new(Mutex::new(State {
            script,
            requests,
            ..State::default()
        })))
    }

    fn state(&self) -> MutexGuard<'_, State> {
        // A panic in one connection leaves a state that is still good to read.
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(super) fn begin_turn(&self, turn: usize) {
        self.state().turn = turn;
    }

    pub(super) fn report(&self, problem: String) {
        self.state().problems.push(problem);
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
        let requests = state.requests.get_mut(turn)?;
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

    pub(super) fn finish(&self) -> (Vec<Vec<RequestRecord>>, Vec<String>) {
        let mut state = self.state();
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
