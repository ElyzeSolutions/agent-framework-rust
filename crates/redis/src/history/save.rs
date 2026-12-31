//! Saves messages one time, whatever happens on the way.
//!
//! - The server writes only when the list is the same as before the read. Else the save reads again.
//! - After an answer that did not come, the next try looks first if the messages are there.

use std::time::Duration;

use agent_framework_agent::new_messages;
use agent_framework_core::Session;
use agent_framework_types::{Error, ErrorKind, Message, Result, Role};
use redis::{Value, cmd, pipe};

use super::trim::first_to_keep;
use super::{RedisHistory, from_the_end, rows};
use crate::connection::Own;
use crate::error::Failure;

/// So often a save starts again because somebody else changed the list, or because an answer did not come.
const MOST_TRIES: u32 = 8;

/// A save of a list of messages.
struct Save<'a> {
    history: &'a RedisHistory,
    key: String,
    messages: &'a [Message],
    /// Their JSON.
    rows: Vec<String>,
    /// Where messages of an earlier try are, when the server got them.
    sent: Option<Sent>,
}

/// What a transaction would leave in the list.
#[derive(Clone, Copy)]
struct Sent {
    /// The place in the list.
    place: usize,
    /// The first one of the messages that were not stored before.
    from: usize,
}

/// How a try ended.
enum Try {
    Saved,
    /// Somebody else changed the list.
    Beaten,
}

/// Where a try failed.
enum Step {
    /// Nothing is written.
    Read(Failure),
    /// The transaction is sent.
    Write(Failure),
}

impl RedisHistory {
    pub(super) async fn write(&self, session: &Session, messages: &[Message]) -> Result<()> {
        let key = self.key_of(session);
        if messages.is_empty() || self.max_messages == Some(0) {
            return Ok(());
        }
        let save = Save {
            history: self,
            key,
            messages,
            rows: rows::write(messages)?,
            sent: None,
        };
        save.run().await
    }
}

impl Save<'_> {
    async fn run(mut self) -> Result<()> {
        let connection = &self.history.connection;
        let mut tries = 0;
        loop {
            let mut own = connection.own().await?;
            let failure = match self.attempt(&mut own).await {
                Ok(end) => {
                    own.give_back(connection);
                    match end {
                        Try::Saved => return Ok(()),
                        Try::Beaten => None,
                    }
                }
                // The server closed a connection that waited for a long time. The next one is new, so this happens one time.
                Err(Step::Read(failure)) if own.is_old && failure.is_broken() => {
                    connection.close_spare();
                    continue;
                }
                Err(Step::Write(failure)) if failure.is_broken() || failure.is_timeout() => {
                    connection.close_spare();
                    Some(failure)
                }
                Err(Step::Read(failure) | Step::Write(failure)) => return Err(failure.into()),
            };
            tries += 1;
            if tries >= MOST_TRIES {
                return Err(match failure {
                    Some(failure) => failure.into(),
                    None => Error::new(
                        ErrorKind::Storage,
                        format!(
                            "Others changed the history in Redis during each of {MOST_TRIES} tries. The messages are not saved."
                        ),
                    ),
                });
            }
            pause(tries).await;
        }
    }

    async fn attempt(&mut self, own: &mut Own) -> Result<Try, Step> {
        let limit = self.history.max_messages;
        // Without a limit the end of the list is enough: one message more than the caller has shows that the list is longer.
        let first = limit.map_or_else(|| from_the_end(self.messages.len() + 1), |_| 0);
        // From the place 1 to the place 0 there is nothing.
        let (sent_first, sent_last) = self.sent.map_or((1, 0), |sent| {
            let count = self.rows.len() - sent.from;
            (sent.place, (sent.place + count).saturating_sub(1))
        });
        // The reads go over the same connection as the watch. They see each change that the watch does not see.
        let mut look = pipe();
        look.cmd("WATCH").arg(&self.key).ignore();
        look.cmd("LLEN").arg(&self.key);
        look.cmd("LRANGE").arg(&self.key).arg(first).arg(-1);
        look.cmd("LRANGE")
            .arg(&self.key)
            .arg(sent_first)
            .arg(sent_last);
        let (length, stored, mine): (usize, Vec<Vec<u8>>, Vec<Vec<u8>>) =
            own.ask(&look).await.map_err(Step::Read)?;
        let is_there = self.sent.is_some_and(|sent| {
            let rows = self.rows.iter().skip(sent.from).map(String::as_bytes);
            rows.eq(mine.iter().map(Vec::as_slice))
        });
        // An entry that is no message keeps its place, so that the places are the ones of the list.
        let read = |row: &Vec<u8>| {
            rows::read(row).unwrap_or_else(|| Message::new(Role::SYSTEM, Vec::new()))
        };
        let mut all: Vec<Message> = stored.iter().map(read).collect();
        let new = new_messages(&all, self.messages);
        let from = self.messages.len() - new.len();
        if is_there || new.is_empty() {
            let _: () = own.ask(&cmd("UNWATCH")).await.map_err(Step::Read)?;
            return Ok(Try::Saved);
        }
        let mut change = pipe();
        change.atomic();
        change.cmd("RPUSH").arg(&self.key);
        for row in self.rows.iter().skip(from) {
            change.arg(row);
        }
        let mut sent = Some(Sent {
            place: length,
            from,
        });
        if let Some(limit) = limit {
            all.extend_from_slice(new);
            let first = first_to_keep(&all, limit);
            if first > 0 {
                change.cmd("LTRIM").arg(&self.key).arg(first).arg(-1);
            }
            // The limit can cut a part of the new messages too.
            let from = from + first.saturating_sub(length);
            let place = length.saturating_sub(first);
            sent = (from < self.rows.len()).then_some(Sent { place, from });
        }
        let answer: Value = own.ask(&change).await.map_err(|failure| {
            self.sent = sent;
            Step::Write(failure)
        })?;
        // The server answers with nothing when the list has changed.
        Ok(match answer {
            Value::Nil => Try::Beaten,
            _ => Try::Saved,
        })
    }
}

/// Waits a little longer each time.
async fn pause(tries: u32) {
    let steps = 1 << tries.saturating_sub(1).min(5);
    tokio::time::sleep(Duration::from_millis(5).saturating_mul(steps)).await;
}
