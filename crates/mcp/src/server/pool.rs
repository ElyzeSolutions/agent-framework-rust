//! The connections of a server, one for each person.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use agent_framework_core::Values;
use agent_framework_core::types::Result;
use tokio::task::JoinHandle;

use super::Core;
use super::connection::Connection;
use super::sign_in::Visit;
use crate::credentials::{CallHeaders, Identity};
use crate::link::SharedHeaders;

#[derive(Clone, Default)]
pub(crate) struct Pool(Arc<Mutex<Places>>);

#[derive(Default)]
struct Places {
    connections: HashMap<Identity, Place>,
    /// Connections that lost their place and that still close. A close of the server waits for them too.
    leaving: Vec<Arc<Connection>>,
    /// Grows with each use. The place with the lowest number waits longest.
    clock: u64,
}

struct Place {
    connection: Arc<Connection>,
    last_use: u64,
}

impl Pool {
    fn lock(&self) -> MutexGuard<'_, Places> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub(crate) fn all(&self) -> Vec<Arc<Connection>> {
        let places = self.lock();
        let placed = places.connections.values().map(|place| &place.connection);
        placed.chain(&places.leaving).map(Arc::clone).collect()
    }

    /// The connection that all persons share, when it was used before.
    pub(crate) fn shared(&self) -> Option<Arc<Connection>> {
        let places = self.lock();
        let place = places.connections.get(&Identity::Shared)?;
        Some(Arc::clone(&place.connection))
    }

    /// Finds or makes the connection of a person. The second value has the connections that must give their place.
    fn get(
        &self,
        identity: Identity,
        principal: Option<String>,
        headers: http::HeaderMap,
        limit: usize,
    ) -> (Arc<Connection>, Vec<Arc<Connection>>) {
        let mut places = self.lock();
        places.clock += 1;
        let now = places.clock;
        if let Some(place) = places.connections.get_mut(&identity) {
            place.last_use = now;
            // The same person can have a new token.
            place.connection.set_headers(headers);
            return (Arc::clone(&place.connection), Vec::new());
        }
        let old = places.shrink_to(limit.saturating_sub(1));
        let connection = Arc::new(Connection::new(
            identity.clone(),
            principal,
            SharedHeaders::new(headers),
        ));
        let place = Place {
            connection: Arc::clone(&connection),
            last_use: now,
        };
        places.connections.insert(identity, place);
        (connection, old)
    }

    /// Takes the connection of a person out. Somebody can still use it.
    fn take(&self, identity: &Identity) -> Option<Arc<Connection>> {
        let mut places = self.lock();
        let place = places.connections.remove(identity)?;
        places.leaving.push(Arc::clone(&place.connection));
        Some(place.connection)
    }

    /// Closes the connections that are too many, when nobody uses them.
    fn trim(&self, limit: usize) {
        // Without a runtime nothing can close now. The next use of the server does it.
        if tokio::runtime::Handle::try_current().is_err() {
            return;
        }
        let old = self.lock().shrink_to(limit);
        for old in old {
            drop(self.end(old));
        }
    }

    /// Closes a connection that lost its place, in a task of its own.
    fn end(&self, connection: Arc<Connection>) -> JoinHandle<()> {
        let pool = self.clone();
        tokio::spawn(async move {
            connection.close().await;
            let mut places = pool.lock();
            places
                .leaving
                .retain(|other| !Arc::ptr_eq(other, &connection));
        })
    }
}

/// Somebody gives a connection back. Many calls at the same time can need more connections than the limit, and the last ones to end close
/// what is too much.
pub(super) struct Trim {
    pool: Pool,
    limit: usize,
}

impl Drop for Trim {
    fn drop(&mut self) {
        self.pool.trim(self.limit);
    }
}

impl Places {
    /// Takes out unused connections until there are not more than `most`.
    fn shrink_to(&mut self, most: usize) -> Vec<Arc<Connection>> {
        let mut old = Vec::new();
        while self.connections.len() > most {
            let Some(place) = self.take_longest_unused() else {
                break;
            };
            self.leaving.push(Arc::clone(&place.connection));
            old.push(place.connection);
        }
        old
    }

    /// Takes out the connection that waits longest. One that somebody uses now stays, also when there are too many then.
    fn take_longest_unused(&mut self) -> Option<Place> {
        let places = self.connections.iter();
        let unused = places.filter(|(_, place)| Arc::strong_count(&place.connection) == 1);
        let (identity, _) = unused.min_by_key(|(_, place)| place.last_use)?;
        let identity = identity.clone();
        self.connections.remove(&identity)
    }
}

impl Core {
    /// Keeps the limit of connections when it goes away. It must go away after the connection.
    pub(super) fn trim(&self) -> Trim {
        Trim {
            pool: self.pool.clone(),
            limit: self.settings.max_people.get(),
        }
    }

    /// The connection of the person in these values. It can be closed.
    pub(crate) async fn connection(&self, values: &Values) -> Result<Visit> {
        let call = self.call_headers(values).await?;
        let identity = Identity::of(&call);
        let principal = call.principal.clone();
        let headers = self.with_fixed(call);
        let limit = self.settings.max_people.get();
        let (connection, old) = self.pool.get(identity, principal, headers, limit);
        for old in old {
            drop(self.pool.end(old));
        }
        let visit = Visit::new(connection, self.trim());
        if self.settings.credentials.is_none() {
            return Ok(visit);
        }
        Ok(visit.with(values.clone()))
    }

    async fn call_headers(&self, values: &Values) -> Result<CallHeaders> {
        match &self.settings.credentials {
            Some(credentials) => credentials.headers(values).await,
            None => Ok(CallHeaders::default()),
        }
    }

    /// Ends the connection of the person in these values, after its open calls.
    pub(crate) async fn close_for(&self, values: &Values) -> Result<()> {
        let call = self.call_headers(values).await?;
        if let Some(connection) = self.pool.take(&Identity::of(&call)) {
            // It ends without a value only when the runtime stops, and then the connection is gone too.
            let _ = self.pool.end(connection).await;
        }
        Ok(())
    }
}
