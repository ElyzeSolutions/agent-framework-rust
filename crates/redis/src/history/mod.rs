//! The messages of conversations in Redis.

mod builder;
mod key;
mod rows;
mod save;
mod trim;

use std::fmt;

use agent_framework_core::telemetry::{features, mark_feature_used};
use agent_framework_core::{BoxFuture, HistoryStore, Session};
use agent_framework_types::{Message, Result, Role};
use redis::cmd;

pub use builder::RedisHistoryBuilder;

use crate::RedisConnection;
use key::Keys;

/// Keeps the messages of conversations in Redis or Valkey.
///
/// Each session is one list, and each message is one entry with its JSON. The lists are the ones of the Python version: both can work on
/// the same server.
///
/// - `save` writes all messages or none, and skips messages that are stored already.
/// - When an answer gets lost, the save looks if the messages are there. When others changed the list in the same moment so that nobody can
///   see it, the save fails and says so.
/// - Two savers of one session do not mix or lose messages: the second one sees that the list has changed, and reads it again.
/// - With a [limit](RedisHistoryBuilder::max_messages) the oldest messages go away. A call always goes together with its result.
///
/// A session id finds the messages of everybody who knows it. When people can choose their session ids, make a history for each tenant
/// or person, with [`tenant_id`](RedisHistoryBuilder::tenant_id).
///
/// ```no_run
/// use agent_framework_core::{HistoryStore, Session};
/// use agent_framework_redis::{RedisConnection, RedisHistory, RedisSettings};
///
/// # async fn run() -> agent_framework_types::Result<()> {
/// let connection = RedisConnection::new(&RedisSettings::new().url("redis://localhost:6379"))?;
/// let history = RedisHistory::builder(connection).application_id("shop").build()?;
/// let messages = history.load(&Session::with_id("chat-42")).await?;
/// # Ok(())
/// # }
/// ```
#[derive(Clone)]
pub struct RedisHistory {
    source_id: String,
    connection: RedisConnection,
    keys: Keys,
    /// The most messages that stay in the server.
    max_messages: Option<usize>,
    /// The most messages that a load gives.
    max_loaded: Option<usize>,
}

impl RedisHistory {
    /// Starts with the default settings. An [`application_id`](RedisHistoryBuilder::application_id) is necessary.
    pub fn builder(connection: RedisConnection) -> RedisHistoryBuilder {
        RedisHistoryBuilder::new(connection)
    }

    /// The key of the list of a session.
    #[must_use]
    pub fn key_of(&self, session: &Session) -> String {
        self.keys.of(session.id())
    }

    /// The number of stored messages of a session.
    ///
    /// # Errors
    ///
    /// The server gave no answer.
    pub async fn count(&self, session: &Session) -> Result<u64> {
        let key = self.key_of(session);
        Ok(self.connection.ask(cmd("LLEN").arg(key)).await?)
    }

    /// Removes all messages of a session.
    ///
    /// # Errors
    ///
    /// The server gave no answer. When the connection broke in the middle and there are messages, it is not known if they are old or new
    /// ones. They stay then.
    pub async fn clear(&self, session: &Session) -> Result<()> {
        let key = self.key_of(session);
        let _: u64 = self.connection.ask(cmd("EXISTS").arg(&key)).await?;
        Ok(self.connection.remove(&[key]).await?)
    }

    async fn read(&self, session: &Session) -> Result<Vec<Message>> {
        let key = self.key_of(session);
        let first = match self.max_loaded {
            Some(0) => return Ok(Vec::new()),
            Some(count) => from_the_end(count),
            None => 0,
        };
        let mut command = cmd("LRANGE");
        command.arg(key).arg(first).arg(-1);
        let found: Vec<Vec<u8>> = self.connection.ask(&command).await?;
        let messages = found.iter().filter_map(|row| rows::read(row));
        if self.max_loaded.is_none() {
            return Ok(messages.collect());
        }
        // The call can be older than the limit. A model refuses a result without its call.
        Ok(messages
            .skip_while(|message| message.role == Role::TOOL)
            .collect())
    }
}

/// The place of the first one of the newest entries, as Redis counts from the end.
fn from_the_end(count: usize) -> i64 {
    i64::try_from(count).map_or(0, |count| -count)
}

impl HistoryStore for RedisHistory {
    fn id(&self) -> &str {
        &self.source_id
    }

    fn load<'a>(&'a self, session: &'a Session) -> BoxFuture<'a, Result<Vec<Message>>> {
        mark_feature_used(features::REDIS);
        Box::pin(self.read(session))
    }

    fn save<'a>(
        &'a self,
        session: &'a Session,
        messages: &'a [Message],
    ) -> BoxFuture<'a, Result<()>> {
        mark_feature_used(features::REDIS);
        Box::pin(self.write(session, messages))
    }
}

impl fmt::Debug for RedisHistory {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("RedisHistory")
            .field("source_id", &self.source_id)
            .field("connection", &self.connection)
            .field("max_messages", &self.max_messages)
            .field("max_loaded", &self.max_loaded)
            .finish_non_exhaustive()
    }
}
