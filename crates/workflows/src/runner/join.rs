//! What a fan-in holds until each of its sources has sent a message.

use agent_framework_core::types::{JsonMap, Result};
use serde_json::{Value, json};

use crate::WorkflowMessage;

/// The messages of each source.
pub(super) type Waiting = Vec<(String, Vec<WorkflowMessage>)>;

/// The messages that wait, and what a failure brings back.
///
/// A run that fails in the middle of a round loses the messages of that round, so nobody can go on with it. What it put into the join
/// must go with it, or a later run gets a list with parts of two runs.
#[derive(Default)]
pub(super) struct Join {
    waiting: Waiting,
    /// What waited when no work was under way for the last time, and did not go to the target since then.
    rest: Waiting,
    /// The target got its list in the round that is under way.
    fired: bool,
}

impl Join {
    pub(super) fn add(&mut self, message: WorkflowMessage) {
        let mut known = self.waiting.iter_mut();
        match known.find(|(id, _)| *id == message.source_id) {
            Some((_, messages)) => messages.push(message),
            None => self
                .waiting
                .push((message.source_id.clone(), vec![message])),
        }
    }

    /// All messages, when each source has sent one.
    pub(super) fn take(&mut self, sources: &[&str]) -> Option<Waiting> {
        let has_message = |source: &&str| self.waiting.iter().any(|(id, _)| id == source);
        if !sources.iter().all(has_message) {
            return None;
        }
        self.fired = true;
        Some(std::mem::take(&mut self.waiting))
    }

    /// No work is under way, so what waits belongs to runs that ended well.
    pub(super) fn settle(&mut self) {
        self.rest.clone_from(&self.waiting);
        self.fired = false;
    }

    /// The round ended well. What the target got never comes back.
    pub(super) fn keep(&mut self) {
        if std::mem::take(&mut self.fired) {
            self.rest.clear();
        }
    }

    /// The round failed, and the run with it.
    pub(super) fn undo(&mut self) {
        self.waiting.clone_from(&self.rest);
        self.fired = false;
    }

    /// Takes the messages of a checkpoint. They can belong to a run that is not over, so a failure does not bring them back before
    /// [`Join::settle`].
    pub(super) fn replace(&mut self, waiting: Waiting) {
        *self = Self {
            waiting,
            ..Self::default()
        };
    }

    /// The form in a checkpoint. `None` when nothing waits.
    pub(super) fn to_json(&self) -> Result<Option<Value>> {
        if self.waiting.is_empty() {
            return Ok(None);
        }
        let mut sources = JsonMap::new();
        for (source, messages) in &self.waiting {
            sources.insert(source.clone(), serde_json::to_value(messages)?);
        }
        Ok(Some(json!({"buffer": sources})))
    }
}

/// Reads what [`Join::to_json`] wrote. `Err` has the reason when there is one.
pub(super) fn read(saved: Value) -> Result<Waiting, Option<serde_json::Error>> {
    let Value::Object(mut saved) = saved else {
        return Err(None);
    };
    let sources = match saved.remove("buffer") {
        None => return Ok(Waiting::new()),
        Some(Value::Object(sources)) => sources,
        Some(_) => return Err(None),
    };
    let read = |(source, messages)| Ok((source, serde_json::from_value(messages)?));
    sources.into_iter().map(read).collect()
}
