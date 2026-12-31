//! Orchestrations that read their history themselves.
//!
//! The code of a workflow waits for the first of steps, entities, inner workflows and events. The SDK has no such wait, so the
//! workflow gets the whole item of the scheduler.

use std::collections::HashMap;
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result};
use durabletask::wire::history_event::EventType;
use durabletask::wire::{OrchestratorRequest, OrchestratorResponse};

/// Runs one turn. An error gives the item back.
pub(crate) type Replayed =
    Arc<dyn Fn(OrchestratorRequest) -> anyhow::Result<OrchestratorResponse> + Send + Sync>;

/// The code by name in small letters and version.
#[derive(Default)]
pub(super) struct Replays(HashMap<(String, String), (String, Replayed)>);

impl Replays {
    pub(super) fn add(&mut self, name: &str, version: &str, signature: String, code: Replayed) {
        let key = (name.to_lowercase(), version.to_owned());
        self.0.insert(key, (signature, code));
    }

    /// True when the same workflow is there already. Another one with the name is an error.
    pub(super) fn has_same(&self, name: &str, version: &str, signature: &str) -> Result<bool> {
        match self.0.get(&(name.to_lowercase(), version.to_owned())) {
            None => Ok(false),
            Some((known, _)) if known == signature => Ok(true),
            Some(_) => Err(Error::new(
                ErrorKind::InvalidValue,
                format!("The worker has another workflow with the name '{name}'."),
            )),
        }
    }

    pub(super) fn find(&self, request: &OrchestratorRequest) -> Option<Replayed> {
        if self.0.is_empty() {
            return None;
        }
        let events = request.past_events.iter().chain(&request.new_events);
        let start = events.filter_map(|event| match &event.event_type {
            Some(EventType::ExecutionStarted(start)) => Some(start),
            _ => None,
        });
        let start = start.into_iter().next()?;
        let version = start.version.clone().unwrap_or_default();
        let found = self.0.get(&(start.name.to_lowercase(), version));
        found.map(|(_, code)| Arc::clone(code))
    }
}
