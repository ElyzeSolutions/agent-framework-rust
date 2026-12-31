//! The history in a session, before and after a strategy worked on it.

use std::sync::Arc;

use agent_framework_core::transcript::{Entry, Marks, MessageKey, Origin, Transcript};
use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_core::{Session, StoredMessages};
use serde_json::Value;

use crate::provider::{Sources, with_marks};

/// The messages as they were when the strategy began.
pub(crate) struct StoredHistory<'a> {
    id: &'a str,
    messages: Vec<Arc<Message>>,
    /// The key and the marks of each one in the transcript.
    known: Vec<(MessageKey, Marks)>,
}

/// What a strategy did with one place of the history.
pub(crate) enum Part {
    /// The stored message, as it is. An old summary of the store is one too: it can say anything about itself.
    Kept,
    Changed(Message),
    Summary(Message),
}

impl Part {
    /// The message, when it is a new summary.
    pub(crate) fn summary(&self) -> Option<&Message> {
        match self {
            Self::Summary(message) => Some(message),
            Self::Kept | Self::Changed(_) => None,
        }
    }
}

impl<'a> StoredHistory<'a> {
    /// `None`: this value of the session is no history, or it has no messages.
    pub(crate) fn read(session: &Session, id: &'a str) -> Result<Option<Self>> {
        let messages = session.read(id, |state: Option<&StoredMessages>| {
            let messages = state.iter().flat_map(|state| &state.messages);
            messages.cloned().map(Arc::new).collect::<Vec<_>>()
        });
        let messages = match messages {
            Ok(messages) => messages,
            Err(_) if !has_messages(session, id)? => return Ok(None),
            Err(error) => {
                let text = format!("The session value '{id}' has a message that cannot be read.");
                return Err(Error::new(ErrorKind::Storage, text).with_source(error));
            }
        };
        Ok((!messages.is_empty()).then_some(Self {
            id,
            messages,
            known: Vec::new(),
        }))
    }

    pub(crate) fn transcript(&mut self) -> Transcript {
        let mut transcript = Transcript::new();
        let origin = Origin::History(self.id.into());
        for message in &self.messages {
            transcript.push(Arc::clone(message), origin.clone());
        }
        let entries = transcript.entries().iter();
        let known = entries.filter_map(|entry| Some((entry.key()?, entry.marks.clone())));
        self.known = known.collect();
        transcript
    }

    /// The messages, to find the ones that a summary replaces.
    pub(crate) fn sources(&self) -> Sources {
        let id: Arc<str> = self.id.into();
        let messages = self.known.iter().zip(&self.messages);
        let named = messages.map(|((key, _), one)| (*key, (Arc::clone(&id), Arc::clone(one))));
        named.collect()
    }

    /// Puts the changed messages into the session. `false`: the messages there are other ones now, and they stay.
    ///
    /// Most messages of a long history do not change, and nothing copies these.
    pub(crate) fn replace(&self, session: &Session, parts: Vec<Part>) -> Result<bool> {
        if parts.iter().all(|part| matches!(part, Part::Kept)) {
            return Ok(true);
        }
        session.update(self.id, |state: &mut StoredMessages| {
            // Somebody can add messages while a model writes the summary. They stay behind the new list.
            let is_same = state.messages.len() >= self.messages.len()
                && self
                    .messages
                    .iter()
                    .zip(&state.messages)
                    .all(|(old, new)| **old == *new);
            if !is_same {
                return false;
            }
            let mut old = std::mem::take(&mut state.messages).into_iter();
            for part in parts {
                state.messages.extend(match part {
                    Part::Kept => old.next(),
                    Part::Changed(message) => old.next().map(|_| message),
                    Part::Summary(message) => Some(message),
                });
            }
            state.messages.extend(old);
            true
        })
    }

    /// The entries have all stored messages in their order, with summaries between them.
    pub(crate) fn parts(&self, entries: Vec<Entry>) -> Vec<Part> {
        let mut stored = self.known.iter().zip(&self.messages).peekable();
        let part = |entry: Entry| {
            let known = stored.next_if(|((key, _), _)| entry.key() == Some(*key));
            let Some(((_, marks), message)) = known else {
                return Part::Summary(with_marks(entry));
            };
            let is_kept = Arc::ptr_eq(message, &entry.message) && entry.marks == *marks;
            if is_kept {
                Part::Kept
            } else {
                Part::Changed(with_marks(entry))
            }
        };
        entries.into_iter().map(part).collect()
    }
}

fn has_messages(session: &Session, id: &str) -> Result<bool> {
    session.read(id, |state: Option<&Value>| {
        let messages = state.and_then(|state| state.get("messages"));
        messages.is_some_and(Value::is_array)
    })
}
