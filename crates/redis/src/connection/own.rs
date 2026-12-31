//! A connection for one transaction.

use redis::FromRedisValue;
use redis::aio::MultiplexedConnection;

use super::{Ask, RedisConnection};
use crate::error::Failure;

/// So many connections wait for the next transaction. More are closed.
const SPARE: usize = 8;

/// A connection that nobody else uses.
///
/// When it is dropped it closes, and the server forgets a transaction that has no end. So a caller that stops waiting leaves nothing
/// behind. Only [`Own::give_back`] keeps it open.
pub(crate) struct Own {
    connection: MultiplexedConnection,
    /// It was in use before, so the server can have closed it.
    pub(crate) is_old: bool,
}

impl RedisConnection {
    /// A connection for a transaction.
    pub(crate) async fn own(&self) -> Result<Own, Failure> {
        let spare = self.spare().pop();
        Ok(match spare {
            Some(connection) => Own {
                connection,
                is_old: true,
            },
            None => Own {
                connection: self.open().await?,
                is_old: false,
            },
        })
    }

    /// Sends one question over a connection for itself.
    #[cfg(feature = "vectors")]
    pub(crate) async fn ask_alone<T: FromRedisValue>(
        &self,
        request: &impl Ask,
    ) -> Result<T, Failure> {
        loop {
            let mut own = self.own().await?;
            match own.ask(request).await {
                // The server closed a connection that waited for a long time. The next one is new, so this happens one time.
                Err(failure) if own.is_old && failure.is_broken() => self.close_spare(),
                Err(failure) => return Err(failure),
                Ok(answer) => {
                    own.give_back(self);
                    return Ok(answer);
                }
            }
        }
    }

    /// Closes the connections that wait. After one of them was lost, the others are probably lost too.
    pub(crate) fn close_spare(&self) {
        let lost = std::mem::take(&mut *self.spare());
        drop(lost);
    }
}

impl Own {
    pub(crate) async fn ask<T: FromRedisValue>(
        &mut self,
        request: &impl Ask,
    ) -> Result<T, Failure> {
        Ok(request.ask(&mut self.connection).await?)
    }

    /// Keeps the connection for the next transaction. Only for one without an open transaction or an open answer.
    pub(crate) fn give_back(self, home: &RedisConnection) {
        let mut spare = home.spare();
        if spare.len() < SPARE {
            spare.push(self.connection);
        }
    }
}
