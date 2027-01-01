//! Changes that must not happen two times.

use redis::{FromRedisValue, cmd};

use super::{Ask, RedisConnection};
use crate::error::Failure;

impl RedisConnection {
    /// Sends a change one time. When the connection breaks, nobody knows if the server did it. A second time could take away what somebody
    /// else wrote after the first one.
    ///
    /// Read something with [`ask`](Self::ask) before it: a connection that the server closed in the meantime shows then.
    pub(crate) async fn change<T: FromRedisValue>(&self, request: &impl Ask) -> Result<T, Failure> {
        let (mut connection, number, _) = self.shared().await?;
        let error = match request.ask(&mut connection).await {
            Ok(answer) => return Ok(answer),
            Err(error) => Failure::Redis(error),
        };
        if error.is_broken() || error.is_timeout() {
            self.forget(number).await;
        }
        Err(match error {
            Failure::Redis(error) if crate::error::is_broken(&error) => Failure::Unclear(error),
            error => error,
        })
    }

    /// Deletes keys.
    pub(crate) async fn remove(&self, keys: &[String]) -> Result<(), Failure> {
        let failure = match self.change::<u64>(cmd("DEL").arg(keys)).await {
            Ok(_) => return Ok(()),
            Err(failure @ Failure::Unclear(_)) => failure,
            Err(failure) => return Err(failure),
        };
        // Without the keys all is as the caller wants it, whoever did it.
        match self.ask::<u64>(cmd("EXISTS").arg(keys)).await {
            Ok(0) => Ok(()),
            _ => Err(failure),
        }
    }
}
