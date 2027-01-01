//! The notes of the worker that has the right to do a turn.

use std::collections::BTreeSet;
use std::fmt;
use std::time::Duration;

use agent_framework_core::Session;
use agent_framework_core::types::{Error, ErrorKind, Result};
use serde_json::Value;
use tokio::sync::Mutex;

use super::record::Record;
use super::{Journal, JournalNote, TurnKey, after};

/// A store can count time a little differently, for example in full seconds.
const MARGIN: Duration = Duration::from_secs(2);

/// The notes of the worker that has the right to do a turn. The right is lost when another worker takes the turn.
pub struct TurnJournal {
    journal: Journal,
    key: TurnKey,
    notes: Mutex<Notes>,
}

/// What an earlier worker left. Run the agent on the session: it goes on where the other one was.
#[derive(Debug, Clone)]
#[non_exhaustive]
pub struct Left {
    /// The session with the results of the finished tools.
    pub session: Session,
    /// The service of the model has the input of the turn already, so the run gets no input. Else it gets the same input again, and the
    /// session knows which parts of it are not new.
    pub has_input: bool,
    /// The numbers of the input messages that the service has. `None`: the notes do not say it.
    pub(crate) inputs: Option<BTreeSet<usize>>,
}

struct Notes {
    record: Record,
    /// The revision in the store. `None`: the store has no note yet.
    revision: Option<String>,
    /// The state of the session that the store has.
    session_revision: Option<u64>,
    /// The input messages that arrived with the workers before this one. `None`: their notes do not say it.
    earlier: Option<BTreeSet<usize>>,
    is_lost: bool,
}

impl TurnJournal {
    pub(super) fn new(
        journal: Journal,
        key: TurnKey,
        record: Record,
        revision: Option<String>,
    ) -> Self {
        let earlier = if record.is_input_sent {
            record.inputs.clone()
        } else {
            Some(BTreeSet::new())
        };
        Self {
            journal,
            key,
            notes: Mutex::new(Notes {
                record,
                revision,
                session_revision: None,
                earlier,
                is_lost: false,
            }),
        }
    }

    /// 1 for the first worker that does this turn.
    pub(crate) async fn attempt(&self) -> u32 {
        self.notes.lock().await.record.attempt
    }

    /// A higher number for each worker that starts this turn.
    pub(crate) async fn starts(&self) -> u64 {
        self.notes.lock().await.record.starts
    }

    /// What an earlier worker left in the middle of this turn.
    ///
    /// # Errors
    /// The session in the notes cannot be read.
    pub async fn left(&self) -> Result<Option<Left>> {
        let notes = self.notes.lock().await;
        let session = notes.record.session.clone().map(serde_json::from_value);
        let session: Option<Session> = session.transpose().map_err(|_| {
            Error::new(
                ErrorKind::Storage,
                "The notes about a turn have a session that cannot be read.",
            )
        })?;
        Ok(session.map(|session| Left {
            has_input: notes.record.is_input_sent && session.service_id().is_some(),
            inputs: notes.record.inputs.clone(),
            session,
        }))
    }

    /// The model answered, so the input arrived.
    pub(super) async fn input_arrived(&self) {
        self.notes.lock().await.record.is_input_sent = true;
    }

    /// Saves the session, when it changed since the last time.
    ///
    /// # Errors
    /// The store does not answer, or another worker has the turn. Then this worker must not start anything.
    pub async fn save(&self, session: &Session) -> Result<()> {
        self.save_with(session, None).await
    }

    /// Also saves which input messages arrived in the conversation of this session.
    pub(super) async fn save_with(
        &self,
        session: &Session,
        arrived: Option<BTreeSet<usize>>,
    ) -> Result<()> {
        let mut notes = self.notes.lock().await;
        let revision = session.revision();
        let all = notes.earlier.as_ref().zip(arrived);
        let inputs = all.map(|(earlier, new)| earlier | &new);
        let is_same = notes.session_revision == Some(revision) && notes.record.inputs == inputs;
        if is_same && !notes.is_lost {
            return Ok(());
        }
        let text = serde_json::to_value(session).map_err(|_| {
            Error::new(ErrorKind::Storage, "The session cannot be written as JSON.")
        })?;
        notes.record.session = Some(text);
        notes.record.inputs = inputs;
        self.write(&mut notes).await?;
        // A change during the write has a higher number, and the next call saves it.
        notes.session_revision = Some(revision);
        Ok(())
    }

    /// Saves the answer. From now on nobody does the turn again.
    ///
    /// # Errors
    /// As in [`TurnJournal::save`].
    pub async fn finish(&self, answer: Value) -> Result<()> {
        let mut notes = self.notes.lock().await;
        notes.record.answer = Some(answer);
        notes.record.session = None;
        self.write(&mut notes).await
    }

    /// Says that this worker is alive. `false`: another worker has the turn.
    ///
    /// # Errors
    /// The store does not answer.
    pub async fn renew(&self) -> Result<bool> {
        let mut notes = self.notes.lock().await;
        self.try_write(&mut notes).await
    }

    /// Gives the turn back, so that the next worker does not wait for the end of the right.
    ///
    /// # Errors
    /// The store does not answer. Then the right ends with its time.
    pub async fn give_back(&self) -> Result<()> {
        let mut notes = self.notes.lock().await;
        notes.record.owner.clear();
        // An end in order is no failed try.
        notes.record.attempt = notes.record.attempt.saturating_sub(1);
        let written = self.try_write(&mut notes).await;
        notes.is_lost = true;
        written.map(drop)
    }

    /// Lives as long as the right to do the turn, and renews it. It ends only when the right is lost.
    pub async fn keep_alive(&self) -> Error {
        loop {
            tokio::time::sleep(self.journal.lease / 4).await;
            match self.renew().await {
                Ok(true) => {}
                Ok(false) => return taken(),
                // The store can come back before the right ends. Until then nothing can be saved, so nothing new starts either.
                Err(error) => tracing::warn!(
                    kind = ?error.kind(),
                    "the right to do a durable turn was not renewed"
                ),
            }
        }
    }

    async fn write(&self, notes: &mut Notes) -> Result<()> {
        if self.try_write(notes).await? {
            Ok(())
        } else {
            Err(taken())
        }
    }

    /// `false`: another worker has the turn.
    async fn try_write(&self, notes: &mut Notes) -> Result<bool> {
        let store = &self.journal.store;
        if notes.is_lost {
            return Ok(false);
        }
        let now = self.journal.clock.wall();
        notes.record.set_right(after(now, self.journal.lease));
        let is_active = !notes.record.owner.is_empty() && notes.record.answer.is_none();
        let keep = if is_active {
            // Without its note, another worker would start the turn beside this one.
            let right = self.journal.lease.saturating_add(MARGIN);
            self.journal.keep.max(right)
        } else {
            self.journal.keep
        };
        let note = JournalNote {
            text: notes.record.write()?,
            expires: after(now, keep),
        };
        let revision = notes.revision.as_deref();
        let mut written = store.write(&self.key, revision, note.clone()).await?;
        // A write can arrive although its answer got lost. Then the note is ours, with a revision that we do not know.
        if written.is_none()
            && let Some(found) = store.read(&self.key).await?
            && let Some(record) = Record::read(&found.text)
            && record.attempt == notes.record.attempt
            && is_ours(&record, notes)
        {
            let revision = Some(found.revision.as_str());
            written = store.write(&self.key, revision, note).await?;
        }
        notes.is_lost = written.is_none();
        notes.revision = written.or_else(|| notes.revision.take());
        Ok(!notes.is_lost)
    }
}

/// A finished note stays: the answer in it can be on its way to somebody.
fn is_ours(found: &Record, notes: &Notes) -> bool {
    let is_same = !found.owner.is_empty() && found.owner == notes.record.owner;
    is_same && (found.answer.is_none() || found.answer == notes.record.answer)
}

fn taken() -> Error {
    Error::new(
        ErrorKind::Cancelled,
        "Another worker does this turn now, so this one stops.",
    )
}

impl fmt::Debug for TurnJournal {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TurnJournal")
            .field("key", &self.key)
            .finish_non_exhaustive()
    }
}
