//! Which messages of a session the workflow has not got yet.

use std::sync::Arc;

use agent_framework_core::types::{JsonMap, Message, Result};
use agent_framework_core::{Session, Turn};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use super::host::Hosted;
use crate::{HistoryKeeper, State};

/// The key in the shared state of a workflow, so a checkpoint has it too.
const MARK: &str = "_conversation";
/// A session names this many turns. Only somebody who goes back to an old checkpoint needs more than the last one.
const MOST: usize = 100;

/// What a workflow says about the state that it holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Mark {
    /// The conversation belongs to this session.
    session: String,
    /// The last turn that began.
    turn: String,
    /// The turn before it. It counts when the last one failed: then the session does not know the last one.
    before: Option<String>,
}

/// The turns that a session knows, the oldest one first. Each has the number of messages that the history had before it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Turns(Vec<(String, usize)>);

impl Turns {
    fn last(&self) -> Option<&String> {
        self.0.last().map(|(turn, _)| turn)
    }

    /// The place in the history after this turn. A history of the length `all` ends after the last turn.
    fn end_of(&self, turn: &str, all: usize) -> Option<usize> {
        let place = self.0.iter().rposition(|(known, _)| known == turn)?;
        let next = self.0.get(place + 1);
        Some(next.map_or(all, |(_, start)| (*start).min(all)))
    }

    fn add(&mut self, turn: String, start: usize) {
        if self.0.iter().any(|(known, _)| *known == turn) {
            return;
        }
        self.0.push((turn, start));
        let old = self.0.len().saturating_sub(MOST);
        self.0.drain(..old);
    }
}

/// One turn of a session with a workflow.
pub(super) struct Talk {
    session: Session,
    /// The key in the session.
    key: String,
    /// The histories among the context providers.
    histories: Vec<Arc<str>>,
    /// The number of messages in the history.
    all: usize,
}

impl Talk {
    /// `agent` is the name of the agent: two agents can share a session.
    pub(super) fn new(session: &Session, agent: &str, histories: Vec<Arc<str>>) -> Self {
        Self {
            session: session.clone(),
            key: format!("_workflow_turns.{agent}"),
            histories,
            all: 0,
        }
    }

    fn turns(&self) -> Result<Turns> {
        Ok(self.session.get(&self.key)?.unwrap_or_default())
    }

    /// Counts the history that the context providers loaded.
    pub(super) fn count(&mut self, turn: &Turn) {
        let loaded = turn.context().iter();
        let loaded = loaded.filter(|(id, _)| self.histories.contains(id));
        self.all = loaded.map(|(_, one)| one.len()).max().unwrap_or(0);
    }

    /// The messages before a new input. `restored` says that the program chose a checkpoint for this run.
    pub(super) fn before_input<W: Hosted>(
        &self,
        workflow: &W,
        turn: &Turn,
        restored: bool,
    ) -> Result<Vec<Message>> {
        let known = match workflow.conversation() {
            HistoryKeeper::Kept => self.known(workflow, restored)?,
            HistoryKeeper::Anew => {
                workflow.forget();
                0
            }
            HistoryKeeper::EachRun => 0,
        };
        let context = turn.context().iter().flat_map(|(id, messages)| {
            // Only the history comes again in each turn. What other context providers add is for this turn.
            let known = if self.histories.contains(id) {
                known
            } else {
                0
            };
            messages.iter().skip(known)
        });
        Ok(context.cloned().collect())
    }

    /// How many messages of the history the workflow has.
    fn known<W: Hosted>(&self, workflow: &W, restored: bool) -> Result<usize> {
        let state = workflow.shared_state();
        let Some(mark) = read(state)? else {
            return Ok(0);
        };
        if mark.session != self.session.id() {
            if !restored {
                // Nobody may see the conversation of another session.
                workflow.forget();
                if let Some(state) = state {
                    state.clear();
                }
            }
            return Ok(0);
        }
        let turns = self.turns()?;
        let known = turns.end_of(&mark.turn, self.all);
        Ok(match (known, &mark.before) {
            (Some(known), _) => known,
            // The first turn failed.
            (None, None) => 0,
            // When the session does not know this turn either, it is older than the state, so the state misses nothing.
            (None, Some(before)) => turns.end_of(before, self.all).unwrap_or(self.all),
        })
    }

    /// A turn begins: from now on, the state and its checkpoints belong to it.
    pub(super) fn begin<W: Hosted>(&self, workflow: &W) -> Result<()> {
        let Some(state) = kept(workflow) else {
            return Ok(());
        };
        let mark = Mark {
            session: self.session.id().to_owned(),
            turn: Uuid::new_v4().to_string(),
            before: self.turns()?.last().cloned(),
        };
        let mark = serde_json::to_value(mark)?;
        state.import(JsonMap::from_iter([(MARK.to_owned(), mark)]));
        Ok(())
    }

    /// A run only went on from a checkpoint. When it belonged to nobody or to another session, it is now the one of this session.
    pub(super) fn adopt<W: Hosted>(&self, workflow: &W) -> Result<()> {
        let mark = read(kept(workflow))?;
        if mark.is_some_and(|mark| mark.session == self.session.id()) {
            return Ok(());
        }
        self.begin(workflow)
    }

    /// The turn ended well, and the history has its messages.
    pub(super) fn end<W: Hosted>(&self, workflow: &W) -> Result<()> {
        let mark = read(kept(workflow))?;
        let Some(mark) = mark.filter(|mark| mark.session == self.session.id()) else {
            return Ok(());
        };
        let add = |turns: &mut Turns| turns.add(mark.turn, self.all);
        self.session.update(&self.key, add)
    }
}

fn kept<W: Hosted>(workflow: &W) -> Option<&State> {
    let state = workflow.shared_state();
    state.filter(|_| workflow.conversation() == HistoryKeeper::Kept)
}

fn read(state: Option<&State>) -> Result<Option<Mark>> {
    state.map_or(Ok(None), |state| state.get(MARK))
}
