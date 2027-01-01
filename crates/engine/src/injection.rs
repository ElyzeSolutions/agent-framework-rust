//! Messages that wait in the session for the next model call.
//!
//! A program or a tool puts them there at any time: before a run, while it works, or while it waits for a person. The run takes them
//! through [`SessionInbox`]. A message that no run took is saved with the session, and the next run takes it.

use agent_framework_core::types::{Message, Result};
use agent_framework_core::{BoxFuture, IntoMessages, MessageSource, Session, keys};

use crate::recovery::left_messages;

/// Puts messages behind the ones that wait already. Two threads can do it at the same time, and no message gets lost.
///
/// # Errors
///
/// The session has something else under the name of the waiting messages.
pub fn enqueue_messages(session: &Session, messages: impl IntoMessages) -> Result<()> {
    let messages = messages.into_messages();
    if messages.is_empty() {
        return Ok(());
    }
    session.update(keys::LATE_MESSAGES, |waiting: &mut Vec<Message>| {
        waiting.extend(messages);
    })
}

/// A copy of the messages that wait. Messages of a run that ended before an answer carried them come first: the next run sends them.
///
/// # Errors
///
/// The session has something else under the name of the waiting messages.
pub fn pending_messages(session: &Session) -> Result<Vec<Message>> {
    let mut all = left_messages(session)?;
    let waiting: Option<Vec<Message>> = session.get(keys::LATE_MESSAGES)?;
    all.extend(waiting.unwrap_or_default());
    Ok(all)
}

/// Gives the waiting messages of a session to a run.
///
/// The run takes them out of the queue in the step in which it reads them, so no second run gets them too. They stay at another place of
/// the session until an answer carries them. So nobody has to put them back after a dropped or failed run: the next one sends them
/// first. Only when the service refuses the request as wrong or as not allowed, they do not come again. The error of a run has them too,
/// see [`PartialRun`](agent_framework_core::PartialRun).
#[derive(Debug, Clone)]
pub struct SessionInbox(Session);

impl SessionInbox {
    /// The waiting messages of this session.
    #[must_use]
    pub fn new(session: &Session) -> Self {
        Self(session.clone())
    }

    fn is_empty(&self) -> Result<bool> {
        self.0
            .read(keys::LATE_MESSAGES, |waiting: Option<&Vec<Message>>| {
                waiting.is_none_or(Vec::is_empty)
            })
    }

    fn take(&self) -> Result<Vec<(String, Message)>> {
        // A run without a message must not change the session. Else the program saves it for nothing.
        if self.is_empty()? {
            return Ok(Vec::new());
        }
        let messages = self
            .0
            .update(keys::LATE_MESSAGES, std::mem::take::<Vec<Message>>)?;
        let with_id = |message| (uuid::Uuid::new_v4().to_string(), message);
        Ok(messages.into_iter().map(with_id).collect())
    }
}

impl MessageSource for SessionInbox {
    fn receive(&self) -> BoxFuture<'_, Result<Vec<(String, Message)>>> {
        Box::pin(std::future::ready(self.take()))
    }

    fn acknowledge<'a>(&'a self, _ids: &'a [String]) -> BoxFuture<'a, Result<()>> {
        Box::pin(std::future::ready(Ok(())))
    }

    fn session(&self) -> Option<&Session> {
        Some(&self.0)
    }

    /// The session stays open: a message that comes after the end of the run waits for the next one.
    fn close(&self) -> BoxFuture<'_, Result<bool>> {
        Box::pin(std::future::ready(self.is_empty()))
    }
}
