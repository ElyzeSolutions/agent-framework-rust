//! Makes the client of several routes.

use std::sync::Arc;
use std::sync::atomic::AtomicBool;

use agent_framework_core::ChatClient;
use agent_framework_core::types::Result;

use super::{KEY, Parts, Route, SessionRoutes, facts};

/// Collects the routes of a [`SessionRoutes`].
#[derive(Clone, Default)]
#[must_use = "`build` makes the client"]
pub struct SessionRoutesBuilder {
    routes: Vec<Route>,
    default_route: Option<String>,
    key: Option<String>,
    owns_clients: bool,
}

impl SessionRoutesBuilder {
    pub(super) fn from_routes(parts: &Parts) -> Self {
        Self {
            routes: parts.routes.clone(),
            default_route: parts.default_route.clone(),
            key: Some(parts.key.clone()),
            owns_clients: parts.owns_clients,
        }
    }

    /// Adds a route. A route with the same name goes away, and the new one takes its place.
    pub fn route(self, name: impl Into<String>, client: impl ChatClient + 'static) -> Self {
        self.shared_route(name, Arc::new(client))
    }

    /// Adds a route to a client that other parts use too.
    pub fn shared_route(mut self, name: impl Into<String>, client: Arc<dyn ChatClient>) -> Self {
        let route = Route {
            name: name.into(),
            client,
        };
        match self.routes.iter_mut().find(|one| one.name == route.name) {
            Some(known) => *known = route,
            None => self.routes.push(route),
        }
        self
    }

    /// Removes a route. A session that has it gets an error until it chooses another one.
    pub fn without_route(mut self, name: &str) -> Self {
        self.routes.retain(|route| route.name != name);
        self
    }

    /// The route of a session that did not choose. Without this call, it is the first route. A name without a client is an error only
    /// for a request that needs it.
    pub fn default_route(mut self, name: impl Into<String>) -> Self {
        self.default_route = Some(name.into());
        self
    }

    /// Names the choice in the session. Two clients in one session need two names to choose apart from each other.
    pub fn choice_name(mut self, name: &str) -> Self {
        // The mark at the start keeps the choice from an agent below that shares the session.
        self.key = Some(format!("{KEY}.{name}"));
        self
    }

    /// Closes the clients together with this one. Without it, the program closes them.
    pub fn owns_clients(mut self, is_on: bool) -> Self {
        self.owns_clients = is_on;
        self
    }

    /// Makes the client.
    ///
    /// # Errors
    ///
    /// The clients cannot be behind one agent, because they keep different names in the session.
    pub fn build(self) -> Result<SessionRoutes> {
        let first = self.routes.first().map(|route| route.name.clone());
        let infos = self.routes.iter().map(|route| route.client.info());
        let infos: Vec<_> = infos.collect();
        Ok(SessionRoutes(Arc::new(Parts {
            info: facts::shared(&infos)?,
            is_mixed: facts::is_mixed(&infos),
            routes: self.routes,
            default_route: self.default_route.or(first),
            key: self.key.unwrap_or_else(|| KEY.to_owned()),
            owns_clients: self.owns_clients,
            is_closed: AtomicBool::new(false),
        })))
    }
}
