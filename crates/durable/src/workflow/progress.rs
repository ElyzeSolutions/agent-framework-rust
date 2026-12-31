//! What a client sees of a workflow while it runs. It is the status of the orchestration.

use std::collections::VecDeque;

use agent_framework_core::types::{Error, Result};
use agent_framework_workflows::{RequestInfo, WorkflowEvent};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::room::{Fit, StatusLimit};
use super::wire::Inside;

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
    /// How many open requests have no room.
    #[serde(skip_serializing_if = "is_zero")]
    pub(super) requests_hidden: usize,
    /// The inner workflows that run now.
    #[serde(skip_serializing_if = "Inside::is_empty")]
    pub(super) subworkflows: Inside,
    /// How many inner workflows have no room.
    #[serde(skip_serializing_if = "is_zero")]
    pub(super) subworkflows_hidden: usize,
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
    limit: StatusLimit,
    /// Only the last ones stay.
    events: VecDeque<Value>,
    bytes: usize,
    dropped: usize,
    pub(super) requests: Vec<RequestInfo>,
    pub(super) inside: Inside,
}

impl Progress {
    pub(super) fn new(shows_events: bool, limit: StatusLimit) -> Self {
        Self {
            shows_events,
            limit,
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
        self.bytes = self.bytes.saturating_add(self.limit.item(&event));
        self.events.push_back(event);
        while self.bytes > self.limit.room()
            && let Some(old) = self.events.pop_front()
        {
            self.bytes = self.bytes.saturating_sub(self.limit.item(&old));
            self.dropped += 1;
        }
        Ok(())
    }

    /// How many of the oldest events have no room beside the open requests. A client needs the requests more.
    fn hidden(&self, room: usize) -> usize {
        let mut left = self.bytes;
        let is_too_much = |event: &&Value| {
            let is_too_much = left > room;
            left = left.saturating_sub(self.limit.item(event));
            is_too_much
        };
        self.events.iter().take_while(is_too_much).count()
    }

    pub(super) fn to_json(&self) -> Value {
        let mut status = json!({ "state": self.phase });
        if let Value::Object(fields) = &mut status {
            let mut add = |name: &str, value: Value| fields.insert(name.to_owned(), value);
            let fit = Fit::new(self.limit, &self.requests, &self.inside);
            if self.shows_events {
                let hidden = self.hidden(fit.left);
                if self.dropped + hidden > 0 {
                    add("events_dropped", (self.dropped + hidden).into());
                }
                let events = self.events.iter().skip(hidden);
                add("events", events.cloned().collect());
            }
            if !fit.requests.is_empty() {
                add("pending_requests", fit.requests.into());
            }
            if fit.requests_hidden > 0 {
                add("requests_hidden", fit.requests_hidden.into());
            }
            if !fit.inside.is_empty() {
                add("subworkflows", json!(fit.inside));
            }
            if fit.inside_hidden > 0 {
                add("subworkflows_hidden", fit.inside_hidden.into());
            }
        }
        status
    }
}
