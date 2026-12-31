//! The answer of an agent as one artifact that is written again when it grows.
//!
//! Each event saves the whole task. So a part for each word would write the store for each word, and the host sends what it has a few
//! times each second. A whole new artifact also shows a text that the agent replaced.

use std::time::Duration;

use agent_framework_a2a::protocol::{Artifact, Part};
use agent_framework_a2a::{Modes, a2a_from_run};
use agent_framework_core::types::{
    AgentResponse, AgentResponseJoiner, AgentResponseUpdate, Content, ContentKind, MergeMode,
    Result, Role,
};
use tokio::time::Instant;

/// The time between two artifacts.
const PAUSE: Duration = Duration::from_millis(250);

/// The state of the artifact at one time.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Snapshot {
    pub(crate) artifact: Artifact,
    pub(crate) is_last: bool,
}

impl Snapshot {
    /// An answer that is complete at once.
    pub(crate) fn whole(parts: Vec<Part>) -> Self {
        Self::new(new_id(), parts, true)
    }

    fn new(artifact_id: String, parts: Vec<Part>, is_last: bool) -> Self {
        let artifact = Artifact {
            artifact_id,
            name: None,
            description: None,
            parts,
            metadata: None,
            extensions: None,
        };
        Self { artifact, is_last }
    }
}

fn new_id() -> String {
    uuid::Uuid::new_v4().simple().to_string()
}

pub(crate) struct Snapshots {
    modes: Modes,
    /// Without texts nobody can read half of an answer, for example half of a JSON object.
    is_incremental: bool,
    artifact_id: String,
    answer: AgentResponseJoiner,
    is_empty: bool,
    sent: Option<Vec<Part>>,
    is_complete: bool,
    last_time: Option<Instant>,
}

fn is_visible(content: &Content) -> bool {
    matches!(
        content.kind,
        ContentKind::Text(_) | ContentKind::Uri(_) | ContentKind::Data(_)
    )
}

impl Snapshots {
    pub(crate) fn new(modes: &Modes) -> Self {
        Self {
            modes: modes.clone(),
            is_incremental: modes.allows("text"),
            artifact_id: new_id(),
            answer: AgentResponseJoiner::new(),
            is_empty: true,
            sent: None,
            is_complete: false,
            last_time: None,
        }
    }

    /// Adds a part of the answer. When it is time, it gives the next artifact.
    pub(crate) fn add(&mut self, update: AgentResponseUpdate) -> Result<Option<Snapshot>> {
        let is_replacement = update.merge_mode == Some(MergeMode::Replace);
        let contents: Vec<Content> = update.contents.into_iter().filter(is_visible).collect();
        if update.role == Some(Role::USER) || (contents.is_empty() && !is_replacement) {
            return Ok(None);
        }
        self.is_empty = false;
        self.answer.push(AgentResponseUpdate {
            contents,
            role: update.role,
            author_name: update.author_name,
            message_id: update.message_id,
            merge_mode: update.merge_mode,
            ..AgentResponseUpdate::default()
        })?;
        let now = Instant::now();
        let is_time = self.last_time.is_none_or(|last| now - last >= PAUSE);
        if !(self.is_incremental && is_time) {
            return Ok(None);
        }
        self.last_time = Some(now);
        self.flush(false)
    }

    /// Takes a whole answer when there were no parts.
    pub(crate) fn add_whole(&mut self, answer: &AgentResponse) -> Result<()> {
        if self.is_empty {
            for update in answer.to_updates() {
                self.add(update)?;
            }
        }
        Ok(())
    }

    /// The artifact as it is now. Nothing when the caller has it already. The last one always goes out one time.
    pub(crate) fn flush(&mut self, is_last: bool) -> Result<Option<Snapshot>> {
        if self.is_empty || self.is_complete {
            return Ok(None);
        }
        let answer = std::mem::take(&mut self.answer).finish()?;
        let parts = a2a_from_run(&answer, Some(&self.modes))?;
        self.answer = answer.into();
        let is_known = match &self.sent {
            None => parts.is_empty(),
            Some(sent) => *sent == parts && !is_last,
        };
        if is_known {
            return Ok(None);
        }
        self.sent = Some(parts.clone());
        self.is_complete = is_last;
        Ok(Some(Snapshot::new(
            self.artifact_id.clone(),
            parts,
            is_last,
        )))
    }
}
