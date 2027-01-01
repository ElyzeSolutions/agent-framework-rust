//! The late messages that a run took from their source, until an answer carries them.
//!
//! The source has forgotten them. When the reader drops the run, or the program ends, they are still here, and the next run sends them.

use std::collections::HashMap;
use std::sync::{Arc, Weak};

use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_core::{Session, keys};
use serde::{Deserialize, Serialize};

use crate::run::{Run, Setup};

/// The entry in the session.
#[derive(Default, Serialize, Deserialize)]
#[serde(transparent)]
struct Taken(Vec<One>);

#[derive(Serialize, Deserialize)]
struct One {
    /// The id of the source. A source that did not hear that the message was taken gives it again.
    id: String,
    message: Message,
    /// The run that has the message. It is dead when the run ended, and in each session that was loaded.
    #[serde(skip)]
    owner: Weak<()>,
}

impl One {
    fn is_left(&self) -> bool {
        self.owner.strong_count() == 0
    }
}

/// The messages of runs that ended without an answer to them.
pub(crate) fn left(session: &Session) -> Result<Vec<Message>> {
    session.read(keys::TAKEN_MESSAGES, |taken: Option<&Taken>| {
        let all = taken.into_iter().flat_map(|taken| &taken.0);
        let left = all.filter(|one| one.is_left());
        left.map(|one| one.message.clone()).collect()
    })
}

/// Forgets some messages. It does not touch a session that has none: the program would save it for nothing.
fn forget(session: &Session, mut is_done: impl FnMut(&One) -> bool) -> Result<()> {
    if !session.contains(keys::TAKEN_MESSAGES) {
        return Ok(());
    }
    let is_empty = session.update(keys::TAKEN_MESSAGES, |taken: &mut Taken| {
        taken.0.retain(|one| !is_done(one));
        taken.0.is_empty()
    })?;
    if is_empty {
        session.remove(keys::TAKEN_MESSAGES);
    }
    Ok(())
}

/// A history saved these messages.
pub(super) fn forget_saved(session: &Session, saved: &[Message]) -> Result<()> {
    if !session.contains(keys::TAKEN_MESSAGES) {
        return Ok(());
    }
    let text = |message: &Message| serde_json::to_string(message).map_err(Error::other);
    // Two equal messages are two messages.
    let mut count: HashMap<String, usize> = HashMap::new();
    for message in saved {
        *count.entry(text(message)?).or_default() += 1;
    }
    forget(session, |one| {
        let count = text(&one.message)
            .ok()
            .and_then(|text| count.get_mut(&text));
        count.is_some_and(|count| {
            let is_saved = *count > 0;
            *count = count.saturating_sub(1);
            is_saved
        })
    })
}

impl Setup {
    /// The session that keeps the taken messages: the one of the caller, or else the one that they come from.
    fn inbox_session(&self) -> Option<&Session> {
        let source = || self.late_messages.as_ref()?.session();
        self.caller_session().or_else(source)
    }
}

impl Run {
    /// Takes over what earlier runs left. A run that still works keeps its messages.
    pub(crate) fn adopt_left(&self) -> Result<Vec<(String, Message)>> {
        let Some(session) = self.setup.inbox_session() else {
            return Ok(Vec::new());
        };
        let has_left = session.read(keys::TAKEN_MESSAGES, |taken: Option<&Taken>| {
            taken.is_some_and(|taken| taken.0.iter().any(One::is_left))
        })?;
        if !has_left {
            return Ok(Vec::new());
        }
        session.update(keys::TAKEN_MESSAGES, |taken: &mut Taken| {
            let left = taken.0.iter_mut().filter(|one| one.is_left());
            let adopted = left.map(|one| {
                one.owner = Arc::downgrade(&self.late.owner);
                (one.id.clone(), one.message.clone())
            });
            adopted.collect()
        })
    }

    /// Directly after the source gave the messages, and before it hears that the run took them.
    pub(crate) fn keep_taken(&self, messages: &[(String, Message)]) -> Result<()> {
        let Some(session) = self.setup.inbox_session().filter(|_| !messages.is_empty()) else {
            return Ok(());
        };
        let messages = messages.iter().map(|(id, message)| One {
            id: id.clone(),
            message: message.clone(),
            owner: Arc::downgrade(&self.late.owner),
        });
        session.update(keys::TAKEN_MESSAGES, |taken: &mut Taken| {
            taken.0.extend(messages);
        })
    }

    /// The service refused the request itself. The same messages would make each later run fail too, so only the error has them.
    pub(crate) fn forget_refused(&self, error: &Error) {
        let is_refused = matches!(
            error.kind(),
            ErrorKind::ChatClientInvalidRequest | ErrorKind::ChatClientContentFilter
        );
        if is_refused && let Err(error) = self.forget_taken() {
            tracing::error!(error = %self.setup.log_text(&error), "The late messages of a refused request stay in the session.");
        }
    }

    /// An answer carried the messages of this run, or another record of the session has them now.
    pub(crate) fn forget_taken(&self) -> Result<()> {
        let Some(session) = self.setup.inbox_session() else {
            return Ok(());
        };
        forget_of(session, &Arc::downgrade(&self.late.owner))
    }
}

/// Another record of the session has the messages of this run.
pub(super) fn forget_of(session: &Session, owner: &Weak<()>) -> Result<()> {
    forget(session, |one| one.owner.ptr_eq(owner))
}
