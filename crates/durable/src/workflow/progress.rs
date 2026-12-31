//! What a client sees of a workflow while it runs. It is the status of the orchestration.

use std::collections::VecDeque;

use agent_framework_core::types::{Error, Result};
use agent_framework_workflows::{RequestInfo, WorkflowEvent};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::wire::Inside;

/// The scheduler saves the status with each turn, and it has a limit for one. So only the last events stay.
const MOST_BYTES: usize = 512 * 1024;

/// What a workflow does now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum WorkflowPhase {
    /// It works.
    #[default]
    Running,
    /// Nothing goes on before a person answers.
    WaitingForHumanInput,
    /// It has all its outputs.
    Completed,
    /// It ended with an error.
    Failed,
}

/// An event with the number of its round.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[non_exhaustive]
pub struct RoundEvent {
    /// The round. The first one is 0.
    pub iteration: usize,
    /// The event.
    pub event: WorkflowEvent,
}

/// The status as it is saved.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
pub(super) struct Shown {
    pub(super) state: WorkflowPhase,
    /// How many events are not in the list any more.
    #[serde(skip_serializing_if = "is_zero")]
    pub(super) events_dropped: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(super) events: Option<Vec<RoundEvent>>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub(super) pending_requests: Vec<RequestInfo>,
    /// The inner workflows that run now.
    #[serde(skip_serializing_if = "Inside::is_empty")]
    pub(super) subworkflows: Inside,
}

#[expect(clippy::trivially_copy_pass_by_ref, reason = "serde gives a reference")]
fn is_zero(count: &usize) -> bool {
    *count == 0
}

/// Collects the status of a run.
#[derive(Default)]
pub(super) struct Progress {
    pub(super) phase: WorkflowPhase,
    pub(super) iteration: usize,
    /// `false`: the status has no events, because the host has little room for it.
    shows_events: bool,
    events: VecDeque<Value>,
    bytes: usize,
    dropped: usize,
    pub(super) requests: Vec<RequestInfo>,
    pub(super) inside: Inside,
}

impl Progress {
    pub(super) fn new(shows_events: bool) -> Self {
        Self {
            shows_events,
            ..Self::default()
        }
    }

    pub(super) fn add(&mut self, event: WorkflowEvent) -> Result<()> {
        if !self.shows_events {
            return Ok(());
        }
        let event = RoundEvent {
            iteration: self.iteration,
            event,
        };
        let event = serde_json::to_value(event).map_err(Error::other)?;
        self.bytes += size(&event);
        self.events.push_back(event);
        while self.bytes > MOST_BYTES
            && let Some(old) = self.events.pop_front()
        {
            self.bytes = self.bytes.saturating_sub(size(&old));
            self.dropped += 1;
        }
        Ok(())
    }

    /// How many of the oldest events have no room beside the open requests. A client needs the requests more.
    fn hidden(&self, room: usize) -> usize {
        let mut left = self.bytes;
        let is_too_much = |event: &&Value| {
            let is_too_much = left > room;
            left = left.saturating_sub(size(event));
            is_too_much
        };
        self.events.iter().take_while(is_too_much).count()
    }

    pub(super) fn to_json(&self) -> Value {
        let mut status = json!({ "state": self.phase });
        if let Value::Object(fields) = &mut status {
            let mut add = |name: &str, value: Value| fields.insert(name.to_owned(), value);
            // Each request was JSON already when it came out of its step.
            let requests = json!(self.requests);
            if self.shows_events {
                let hidden = self.hidden(MOST_BYTES.saturating_sub(size(&requests)));
                if self.dropped + hidden > 0 {
                    add("events_dropped", (self.dropped + hidden).into());
                }
                let events = self.events.iter().skip(hidden);
                add("events", events.cloned().collect());
            }
            if !self.requests.is_empty() {
                add("pending_requests", requests);
            }
            if !self.inside.is_empty() {
                add("subworkflows", json!(self.inside));
            }
        }
        status
    }
}

/// About the length of the JSON text. It does not count each escape.
fn size(value: &Value) -> usize {
    match value {
        Value::Null | Value::Bool(_) => 5,
        Value::Number(_) => 20,
        Value::String(text) => text.len() + 3,
        Value::Array(items) => items.iter().map(size).sum::<usize>() + 2,
        Value::Object(fields) => {
            let fields = fields.iter();
            fields
                .map(|(name, value)| name.len() + 4 + size(value))
                .sum::<usize>()
                + 2
        }
    }
}
