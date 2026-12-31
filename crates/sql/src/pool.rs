//! Open connections for the next operation.

use std::ops::{Deref, DerefMut};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use agent_framework_core::BoxFuture;
use agent_framework_types::{Error, ErrorKind, Result};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::time::{Instant, timeout};

/// How long an operation waits for a connection.
const PATIENCE: Duration = Duration::from_secs(30);
/// How long a connection stays open when nobody uses it.
const MAX_IDLE: Duration = Duration::from_secs(600);

/// Opens connections.
pub trait Connector: Send + Sync + 'static {
    /// A connection.
    type Connection: Send + 'static;

    /// Opens a connection.
    fn connect(&self) -> BoxFuture<'_, Result<Self::Connection>>;

    /// False when the server closed a connection that nobody has used for this time.
    fn is_alive<'a>(
        &'a self,
        connection: &'a mut Self::Connection,
        idle: Duration,
    ) -> BoxFuture<'a, bool>;
}

/// Keeps connections open for the next operation.
///
/// It opens a connection only when an operation needs one, and never more than its limit at the same time.
pub struct Pool<C: Connector>(Arc<Inner<C>>);

struct Inner<C: Connector> {
    connector: C,
    idle: Mutex<Vec<(Instant, C::Connection)>>,
    slots: Arc<Semaphore>,
}

impl<C: Connector> Inner<C> {
    /// Only plain changes happen under this lock, so the list is whole even when a thread has panicked.
    fn idle(&self) -> MutexGuard<'_, Vec<(Instant, C::Connection)>> {
        self.idle.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// A connection for one operation.
///
/// Give it back with [`Lease::give_back`] when it has no open work. A lease that is only dropped closes its connection: a caller that
/// stops in the middle leaves it in a state that nobody knows, and the server takes an open transaction back.
#[must_use = "the connection closes when this value is dropped"]
pub struct Lease<C: Connector> {
    connection: C::Connection,
    pool: Arc<Inner<C>>,
    _slot: OwnedSemaphorePermit,
}

impl<C: Connector> Pool<C> {
    /// A pool with at most this number of connections. It opens none yet.
    pub fn new(connector: C, most: usize) -> Self {
        Self(Arc::new(Inner {
            connector,
            idle: Mutex::default(),
            slots: Arc::new(Semaphore::new(most.max(1))),
        }))
    }

    /// Takes an open connection, or opens one.
    ///
    /// # Errors
    ///
    /// The pool is closed, no connection became free in 30 seconds, or the server does not answer.
    pub async fn get(&self) -> Result<Lease<C>> {
        timeout(PATIENCE, self.take()).await.map_err(|_| {
            Error::new(
                ErrorKind::TimedOut,
                "The database gave no connection in 30 seconds.",
            )
        })?
    }

    async fn take(&self) -> Result<Lease<C>> {
        let slots = Arc::clone(&self.0.slots);
        let slot = slots
            .acquire_owned()
            .await
            .map_err(|_| Error::new(ErrorKind::Integration, "The connection pool is closed."))?;
        let mut open = None;
        while let Some((since, mut connection)) = self.newest() {
            let idle = since.elapsed();
            if idle < MAX_IDLE && self.0.connector.is_alive(&mut connection, idle).await {
                open = Some(connection);
                break;
            }
        }
        let connection = match open {
            Some(connection) => connection,
            None => self.0.connector.connect().await?,
        };
        Ok(Lease {
            connection,
            pool: Arc::clone(&self.0),
            _slot: slot,
        })
    }

    fn newest(&self) -> Option<(Instant, C::Connection)> {
        self.0.idle().pop()
    }

    /// Closes the connections. A connection in use closes at the end of its operation.
    pub fn close(&self) {
        self.0.slots.close();
        let idle = std::mem::take(&mut *self.0.idle());
        drop(idle);
    }
}

impl<C: Connector> Lease<C> {
    /// Keeps the connection for the next operation.
    pub fn give_back(self) {
        // The list is in the order of the time, so the old ones are at its start.
        let mut idle = self.pool.idle();
        let old = idle.partition_point(|(since, _)| since.elapsed() >= MAX_IDLE);
        let old: Vec<_> = idle.drain(..old).collect();
        // `close` closes the slots first and then takes this lock, so no connection stays in a closed pool.
        if !self.pool.slots.is_closed() {
            idle.push((Instant::now(), self.connection));
        }
        drop(idle);
        drop(old);
    }
}

impl<C: Connector> Deref for Lease<C> {
    type Target = C::Connection;

    fn deref(&self) -> &Self::Target {
        &self.connection
    }
}

impl<C: Connector> DerefMut for Lease<C> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.connection
    }
}
