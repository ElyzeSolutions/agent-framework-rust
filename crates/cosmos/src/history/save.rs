//! Saves messages one time, whatever happens on the way.
//!
//! - The id of a document depends on the document before it, and the batch has a condition on the `ETag` of that document. So a writer
//!   that did not see the newest state of the conversation fails as a whole. It reads again and goes on.
//! - After an unclear answer the writer looks for its own documents before it sends them again.
//! - When it cannot look, it leaves a note in the session. The next save starts with the note.

use std::iter::successors;
use std::time::Duration;

use agent_framework_agent::new_messages;
use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_core::{Session, stored_json};
use agent_framework_transport::unix_nanos;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::document::{Stored, Target, next_sort_key};
use super::read::newest;
use super::{CosmosHistory, MOST_TRIES, limits};
use crate::{Container, CosmosError, CosmosErrorKind, ItemResult, Operation};

/// Waits a little longer each time.
pub(super) async fn pause(tries: u32) {
    let steps = 1 << tries.saturating_sub(1).min(5);
    tokio::time::sleep(Duration::from_millis(50).saturating_mul(steps)).await;
}

/// A batch whose answer never came. It is a part of the state of the session.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Pending {
    /// The first document of the batch.
    id: String,
    sort_key: i64,
    /// Its message in the list of the caller.
    first: usize,
    count: usize,
}

/// The end of the conversation, where the next document goes.
struct End {
    id: String,
    etag: Option<String>,
    sort_key: Option<i64>,
}

/// One batch.
struct Batch {
    operations: Vec<Operation>,
    /// The first and the last document.
    first: (String, i64),
    last: (String, i64),
    count: usize,
}

struct Writer<'a> {
    history: &'a CosmosHistory,
    container: &'a dyn Container,
    target: Target,
    messages: &'a [Message],
    /// How many messages of the list are stored.
    done: usize,
    /// The JSON of the messages from `offset`, with its size.
    json: Vec<(Value, usize)>,
    offset: usize,
    end: Option<End>,
    /// Smaller than the limit after the service refused a batch as too large.
    most: usize,
}

impl CosmosHistory {
    pub(super) fn pending_key(&self) -> String {
        format!("{}_pending_write", self.source_id)
    }

    pub(super) async fn write_messages(
        &self,
        session: &Session,
        messages: &[Message],
    ) -> Result<()> {
        if messages.is_empty() {
            return Ok(());
        }
        let target = self.target(session)?;
        let container = self.open().await?;
        let mut writer = Writer {
            history: self,
            container: &*container,
            target,
            messages,
            done: 0,
            json: Vec::new(),
            offset: 0,
            end: None,
            most: self.max_batch_size,
        };
        writer.look().await?;
        let key = self.pending_key();
        if let Some(pending) = session.get::<Pending>(&key)? {
            writer.settle(&pending).await?;
        }
        writer.prepare()?;
        match writer.write().await {
            Ok(()) => {
                session.remove(&key);
                Ok(())
            }
            Err((error, pending)) => {
                if let Some(pending) = pending {
                    session.set(&key, pending);
                }
                Err(error)
            }
        }
    }
}

impl Writer<'_> {
    fn rest(&self) -> &[Message] {
        self.messages.get(self.done..).unwrap_or_default()
    }

    /// Reads the end of the conversation and skips the messages that are there. One message more than the caller has is enough to
    /// see that the conversation is longer.
    async fn look(&mut self) -> Result<(), CosmosError> {
        let count = self.rest().len() + 1;
        let mut stored = newest(self.container, &self.target, count).await?;
        let end = stored.last_mut().map(|last| End {
            id: last.id.clone(),
            etag: last.etag.take(),
            sort_key: last.sort_key,
        });
        let known: Vec<_> = stored.into_iter().filter_map(|one| one.message).collect();
        self.done = self.messages.len() - new_messages(&known, self.rest()).len();
        self.end = end;
        Ok(())
    }

    /// True when all documents of a batch are there, and each one has the message that this writer sends.
    ///
    /// The first document is no proof for the others. Another writer can have the same start, and a caller can come back with another
    /// answer to the same question.
    async fn is_stored(
        &self,
        (id, sort_key): (&str, i64),
        messages: Option<&[Message]>,
    ) -> Result<bool, CosmosError> {
        let Some(messages) = messages.filter(|messages| !messages.is_empty()) else {
            return Ok(false);
        };
        // Each place of a batch follows directly from the one before it, and so does each id.
        let places = successors(Some(sort_key), |place| Some(next_sort_key(0, Some(*place))));
        let places: Vec<_> = places.take(messages.len()).collect();
        let rest = " AND c.sort_key >= @first AND c.sort_key <= @last ORDER BY c.sort_key ASC";
        let query = self.target.query(Stored::FIELDS, rest);
        let query = query.with("@first", sort_key);
        let query = query.with("@last", places.last().copied().unwrap_or(sort_key));
        let found = self.container.query(&query).await?;
        let mut found = found.iter().map(Stored::read);
        let mut id = id.to_owned();
        for (place, message) in places.into_iter().zip(messages) {
            let is_same = found
                .find(|stored| stored.id == id)
                .is_some_and(|stored| stored.sort_key == Some(place) && stored.has(message));
            if !is_same {
                return Ok(false);
            }
            id = self.target.next_id(Some(&id), Some(place));
        }
        Ok(true)
    }

    /// Looks what became of a batch of an earlier save.
    async fn settle(&mut self, pending: &Pending) -> Result<(), CosmosError> {
        let end = pending.first.saturating_add(pending.count);
        let messages = self.messages.get(pending.first..end);
        let first = (pending.id.as_str(), pending.sort_key);
        if self.is_stored(first, messages).await? {
            self.done = self.done.max(end);
        }
        Ok(())
    }

    /// Writes the messages as JSON. It finds a message that can never be stored before the first request.
    fn prepare(&mut self) -> Result<()> {
        self.offset = self.done;
        let mut json = Vec::with_capacity(self.rest().len());
        for (index, message) in self.messages.iter().enumerate().skip(self.done) {
            let value = stored_json(message)?;
            let size = value.to_string().len();
            if size > limits::DOCUMENT_BYTES {
                return Err(too_large(index, message));
            }
            json.push((value, size));
        }
        self.json = json;
        Ok(())
    }

    fn batch(&self) -> Batch {
        let mut operations = Vec::new();
        let mut before = self.end.as_ref().map(|end| end.id.clone());
        let mut sort_key = self.end.as_ref().and_then(|end| end.sort_key);
        if let Some(End {
            id,
            etag: Some(etag),
            ..
        }) = &self.end
        {
            operations.push(Operation::Read {
                id: id.clone(),
                if_match: Some(etag.clone()),
            });
        }
        let now = unix_nanos(self.history.clock.wall());
        let most = self.most.min(limits::OPERATIONS - operations.len());
        let mut bytes = 0;
        let mut first = None;
        let mut count = 0;
        for (message, size) in self.json.iter().skip(self.done - self.offset).take(most) {
            // The fields around the message, and the ids of a caller, have a size too.
            bytes += size + 512 + self.target.session_id.len() + self.target.source_id.len();
            if count > 0 && bytes > limits::BATCH_BYTES {
                break;
            }
            let id = self.target.next_id(before.as_deref(), sort_key);
            let place = next_sort_key(now, sort_key);
            let ttl = self.history.ttl;
            let document = self
                .target
                .document(id.clone(), place, message.clone(), ttl);
            operations.push(Operation::Create(document));
            first.get_or_insert_with(|| (id.clone(), place));
            before = Some(id);
            sort_key = Some(place);
            count += 1;
        }
        Batch {
            operations,
            first: first.unwrap_or_default(),
            last: (before.unwrap_or_default(), sort_key.unwrap_or_default()),
            count,
        }
    }

    /// Writes all batches. The note goes with an error when nobody knows if the last batch is stored.
    async fn write(&mut self) -> Result<(), (Error, Option<Pending>)> {
        let partition = self.target.partition();
        let mut tries = 0;
        let mut batch = self.batch();
        while batch.count > 0 {
            let error = match self.container.batch(&partition, &batch.operations).await {
                Ok(results) => {
                    self.take(&batch, results);
                    tries = 0;
                    batch = self.batch();
                    continue;
                }
                Err(error) => error,
            };
            tries += 1;
            let was_beaten = match error.kind() {
                CosmosErrorKind::TooLarge if batch.count > 1 => {
                    self.most = batch.count / 2;
                    batch = self.batch();
                    continue;
                }
                CosmosErrorKind::TooLarge => {
                    let error = match self.rest().first() {
                        Some(message) => too_large(self.done, message).with_source(error),
                        None => error.into(),
                    };
                    return Err((error, None));
                }
                CosmosErrorKind::Conflict | CosmosErrorKind::Changed => true,
                // The end of the conversation is gone, not the container.
                CosmosErrorKind::NotFound if error.operation().is_some() => true,
                CosmosErrorKind::Unclear => false,
                _ => return Err((error.into(), None)),
            };
            let pending = Pending {
                id: batch.first.0.clone(),
                sort_key: batch.first.1,
                first: self.done,
                count: batch.count,
            };
            if tries >= MOST_TRIES {
                return Err((error.into(), (!was_beaten).then_some(pending)));
            }
            if !was_beaten {
                pause(tries).await;
            }
            // The condition on the end of the conversation failed: somebody cleared it. So the save starts again from the first message.
            let is_replaced = was_beaten && error.kind() != CosmosErrorKind::Conflict;
            // Also a lost race can be a race with an own request whose answer was lost.
            let first = (batch.first.0.as_str(), batch.first.1);
            let looked = async {
                if self
                    .is_stored(first, self.rest().get(..batch.count))
                    .await?
                {
                    self.done += batch.count;
                    self.look_only_for_the_end().await?;
                    return Ok(true);
                }
                if is_replaced {
                    self.done = 0;
                }
                if was_beaten {
                    self.look().await?;
                }
                Ok(was_beaten)
            };
            match looked.await {
                Ok(true) => {
                    if self.done < self.offset {
                        self.prepare().map_err(|error| (error, None))?;
                    }
                    batch = self.batch();
                }
                // The same batch again: when the lost request arrives late, one of the two fails.
                Ok(false) => {}
                Err(second) => {
                    let second: CosmosError = second;
                    return Err((Error::from(second), Some(pending)));
                }
            }
        }
        Ok(())
    }

    /// After an own batch the next messages are new. They must not be compared again: a person can say the same thing two times.
    async fn look_only_for_the_end(&mut self) -> Result<(), CosmosError> {
        let last = newest(self.container, &self.target, 1).await?.pop();
        self.end = last.map(|last| End {
            id: last.id,
            etag: last.etag,
            sort_key: last.sort_key,
        });
        Ok(())
    }

    fn take(&mut self, batch: &Batch, results: Vec<ItemResult>) {
        self.done += batch.count;
        self.end = Some(End {
            id: batch.last.0.clone(),
            etag: results.into_iter().next_back().and_then(|last| last.etag),
            sort_key: Some(batch.last.1),
        });
    }
}

fn too_large(index: usize, message: &Message) -> Error {
    let text = format!(
        "Message {index} ({}) is larger than 2 MB. Azure Cosmos DB cannot store it.",
        message.role
    );
    Error::new(ErrorKind::InvalidValue, text)
}
