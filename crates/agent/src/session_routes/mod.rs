//! Several models behind one client, and each session has its own choice.

mod builder;
mod facts;

use std::fmt;
use std::sync::Arc;

use agent_framework_core::types::{Error, ErrorKind, JsonMap, Result};
use agent_framework_core::{
    BoxFuture, ChatClient, ChatRequest, ChatStream, ClientInfo, Session, Tool,
};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

pub use builder::SessionRoutesBuilder;

/// The key of the choice in the session.
const KEY: &str = "_session_routes";

/// The session of the run. A model client finds it in the values of its request.
///
/// A [`ChatAgent`](crate::ChatAgent) sets it new for each run, so a value of the caller never counts, and an agent below it does not get
/// it. An agent of your own that calls a [`SessionRoutes`] itself gives it with
/// [`Values::with`](agent_framework_core::Values::with).
#[derive(Debug, Clone, PartialEq)]
pub struct CurrentSession(pub Session);

/// A client that gives each request to the model that the session has chosen.
///
/// The choice has a name, and it stays in the session, also after a restart of the program. A new session takes the default route.
///
/// ```
/// use agent_framework_agent::{ChatAgent, SessionRoutes};
/// use agent_framework_core::{AgentExt, ChatClient, Session, types::Result};
///
/// # async fn example(small: impl ChatClient + 'static, large: impl ChatClient + 'static) -> Result<()> {
/// let routes = SessionRoutes::builder().route("small", small).route("large", large).build()?;
/// let agent = ChatAgent::builder(routes.clone()).build()?;
/// let session = Session::new();
/// agent.run("Hello").session(&session).await?;
/// routes.set_active_route(&session, "large")?;
/// agent.run("Now think hard.").session(&session).await?;
/// # Ok(())
/// # }
/// ```
///
/// - It works only inside of a run with a session. Without one, a request is an error.
/// - The choice counts from the next model call on, also in a run that works now.
/// - A model name in the options of the agent or of the run goes to each route. Leave it out, and each client takes its own.
/// - A conversation that a service keeps cannot go to a client of another service. When only some of the services keep conversations by
///   default, the agent must set the option `store` to `false`, so that the program keeps them all.
///
/// A copy has the same routes. Nothing changes them; [`to_builder`](Self::to_builder) makes a client with other ones.
#[derive(Clone)]
pub struct SessionRoutes(Arc<Parts>);

struct Parts {
    routes: Vec<Route>,
    default_route: Option<String>,
    key: String,
    owns_clients: bool,
    /// How many of the routes are closed.
    closed: Mutex<usize>,
    info: ClientInfo,
    /// Some services keep a conversation by default and others do not.
    is_mixed: bool,
}

#[derive(Clone)]
struct Route {
    name: String,
    client: Arc<dyn ChatClient>,
}

/// The choice of a session.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct Choice {
    active_route: Option<String>,
    /// What another version wrote.
    #[serde(flatten)]
    more: JsonMap,
}

impl SessionRoutes {
    /// Starts a client without routes.
    pub fn builder() -> SessionRoutesBuilder {
        SessionRoutesBuilder::default()
    }

    /// Starts another client with the routes of this one. It reads the same choice of a session.
    pub fn to_builder(&self) -> SessionRoutesBuilder {
        SessionRoutesBuilder::from_routes(&self.0)
    }

    /// The names of the routes in their order.
    pub fn names(&self) -> impl Iterator<Item = &str> {
        self.0.routes.iter().map(|route| route.name.as_str())
    }

    /// The client of a route.
    #[must_use]
    pub fn client(&self, route: &str) -> Option<&Arc<dyn ChatClient>> {
        let mut routes = self.0.routes.iter();
        let found = routes.find(|known| known.name == route)?;
        Some(&found.client)
    }

    /// The client of the default route.
    #[must_use]
    pub fn default_client(&self) -> Option<&Arc<dyn ChatClient>> {
        self.client(self.0.default_route.as_deref()?)
    }

    /// The name of the route of this session. A session without a choice has the default route. The route can be gone.
    ///
    /// # Errors
    ///
    /// There is no choice and no default route, or the choice in the session has a wrong form.
    pub fn active_route(&self, session: &Session) -> Result<String> {
        let choice: Option<Choice> = session.get(&self.0.key)?;
        let chosen = choice.and_then(|choice| choice.active_route);
        chosen
            .or_else(|| self.0.default_route.clone())
            .ok_or_else(|| refuse("The session has no route, and there is no default route."))
    }

    /// The client that gets the next request of this session.
    ///
    /// # Errors
    ///
    /// The session has no route, or its route is gone.
    pub fn active_client(&self, session: &Session) -> Result<&Arc<dyn ChatClient>> {
        self.active(session).map(|(_, client)| client)
    }

    fn active(&self, session: &Session) -> Result<(String, &Arc<dyn ChatClient>)> {
        let route = self.active_route(session)?;
        match self.client(&route) {
            Some(client) => Ok((route, client)),
            None => Err(refuse(format!(
                "The session has the route '{route}', but there is no client with this name."
            ))),
        }
    }

    /// Chooses the route of this session.
    ///
    /// # Errors
    ///
    /// - There is no route with this name. The session keeps its choice.
    /// - A service keeps the conversation of the session, and the route goes to another service.
    pub fn set_active_route(&self, session: &Session, route: &str) -> Result<()> {
        let refuse = |text| Err(Error::new(ErrorKind::InvalidValue, text));
        let Some(client) = self.client(route) else {
            return refuse(format!("There is no route with the name '{route}'."));
        };
        if session.service_id().is_some() {
            let known = self.active_client(session);
            if !known.is_ok_and(|known| facts::is_same_service(known.info(), client.info())) {
                return refuse(format!(
                    "The session cannot change to the route '{route}': a service keeps its conversation, and the route goes to another service."
                ));
            }
        }
        self.write(session, route.to_owned())
    }

    fn write(&self, session: &Session, route: String) -> Result<()> {
        session.update(&self.0.key, |choice: &mut Choice| {
            choice.active_route = Some(route);
        })
    }

    /// Finds the client of a request. The session keeps the route of its first request, also when the default changes later.
    fn select(&self, request: &ChatRequest) -> Result<&Arc<dyn ChatClient>> {
        let Some(CurrentSession(session)) = request.call.values.get() else {
            return Err(refuse(
                "This client chooses a model by the session of a run. Use it in an agent, and give the run a session.",
            ));
        };
        // The agent decides about the history before it knows the route. For one of them it would save nothing.
        if self.0.is_mixed && request.options.store != Some(false) {
            return Err(refuse(
                "Some of the routes keep the conversation in their service and others do not. Set the option `store` of the agent to false.",
            ));
        }
        let (route, client) = self.active(session)?;
        if !session.contains(&self.0.key) {
            self.write(session, route)?;
        }
        Ok(client)
    }
}

fn refuse(text: impl Into<String>) -> Error {
    Error::new(ErrorKind::ChatClientInvalidRequest, text.into())
}

impl ChatClient for SessionRoutes {
    fn info(&self) -> &ClientInfo {
        &self.0.info
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        match self.select(&request) {
            Ok(client) => client.respond(request),
            Err(error) => ChatStream::from_error(error),
        }
    }

    /// The tool of the default route. It is there only when all routes go to one service, because no other one knows it.
    fn web_search_tool(&self) -> Option<Tool> {
        self.only_service()?.web_search_tool()
    }

    fn shell_tool(&self, tool: Tool) -> Result<Option<Tool>> {
        self.only_service()
            .map_or(Ok(None), |client| client.shell_tool(tool))
    }

    /// Closes the clients when this one owns them, each one time. A second call does nothing, also on a copy. When somebody stopped to wait
    /// for the first one, it goes on from there.
    fn close(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            if !self.0.owns_clients {
                return Ok(());
            }
            let mut closed = self.0.closed.lock().await;
            let mut end = Ok(());
            while let Some((earlier, [route, ..])) = self.0.routes.split_at_checked(*closed) {
                let is_same = |known: &Route| Arc::ptr_eq(&known.client, &route.client);
                if !earlier.iter().any(is_same) {
                    end = end.and(route.client.close().await);
                }
                *closed += 1;
            }
            end
        })
    }
}

impl SessionRoutes {
    fn only_service(&self) -> Option<&Arc<dyn ChatClient>> {
        let client = self.default_client()?;
        let mut others = self.0.routes.iter();
        others
            .all(|other| facts::is_same_service(client.info(), other.client.info()))
            .then_some(client)
    }
}

impl fmt::Debug for SessionRoutes {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("SessionRoutes")
            .field("names", &self.names().collect::<Vec<_>>())
            .field("default_route", &self.0.default_route)
            .finish_non_exhaustive()
    }
}
