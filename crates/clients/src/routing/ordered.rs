//! One client after the other.

use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_core::{BoxFuture, ChatClient};

use super::owned::close_all;
use super::{Attempt, Router, RoutingContext};

/// Tries the clients in their order. After the last one the caller gets the last error.
///
/// Each request starts with the first client again. A client can be in the list several times.
pub struct OrderedRouter {
    clients: Vec<Arc<dyn ChatClient>>,
    stays_open: bool,
}

impl OrderedRouter {
    /// Tries these clients.
    ///
    /// # Errors
    ///
    /// There is no client.
    pub fn new(clients: impl IntoIterator<Item = Arc<dyn ChatClient>>) -> Result<Self> {
        let clients: Vec<_> = clients.into_iter().collect();
        if clients.is_empty() {
            return Err(Error::new(
                ErrorKind::InvalidValue,
                "At least one client must be provided.",
            ));
        }
        Ok(Self {
            clients,
            stays_open: false,
        })
    }

    /// The clients belong to somebody else: closing the router does not close them.
    #[must_use]
    pub fn leave_open(mut self) -> Self {
        self.stays_open = true;
        self
    }

    /// The clients.
    #[must_use]
    pub fn clients(&self) -> &[Arc<dyn ChatClient>] {
        &self.clients
    }
}

impl Router for OrderedRouter {
    fn select<'a>(
        &'a self,
        context: &'a mut RoutingContext,
    ) -> BoxFuture<'a, Result<Arc<dyn ChatClient>>> {
        let next = self.clients.get(context.attempts.len());
        Box::pin(std::future::ready(next.cloned().ok_or_else(|| {
            Error::new(ErrorKind::ChatClient, "There is no other client to try.")
        })))
    }

    fn finished<'a>(
        &'a self,
        context: &'a mut RoutingContext,
        attempt: &'a Attempt,
        is_last: bool,
    ) -> BoxFuture<'a, Result<()>> {
        // The context has the earlier tries, and this one is the next.
        let is_exhausted = !is_last && context.attempts.len() + 1 >= self.clients.len();
        let error = attempt.error.clone().filter(|_| is_exhausted);
        Box::pin(std::future::ready(error.map_or(Ok(()), Err)))
    }

    fn close(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async {
            if self.stays_open {
                return Ok(());
            }
            close_all(&self.clients).await
        })
    }
}
