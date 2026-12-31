//! A client that gives each session its own model.

mod ending;
mod requests;

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

use agent_framework_agent::{ChatAgent, SessionRoutes, SessionRoutesBuilder};
use agent_framework_core::types::{ErrorKind, Result};
use agent_framework_core::{
    AgentExt as _, BoxFuture, ChatClient, ChatRequest, ChatStream, ClientInfo, Session,
};
use agent_framework_testkit::{Reply, in_time, restored, say};

/// A model that always says its name and counts how often somebody closed it.
#[derive(Clone)]
struct Named {
    client: agent_framework_testkit::FakeClient,
    name: &'static str,
    closed: Arc<AtomicUsize>,
}

impl Named {
    fn new(name: &'static str) -> Self {
        let info = ClientInfo {
            provider: format!("provider-{name}").into(),
            ..ClientInfo::default()
        };
        Self {
            client: agent_framework_testkit::FakeClient::default().with_info(info),
            name,
            closed: Arc::default(),
        }
    }

    fn closed(&self) -> usize {
        self.closed.load(Ordering::SeqCst)
    }
}

impl ChatClient for Named {
    fn info(&self) -> &ClientInfo {
        self.client.info()
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        let client = self.client.clone().then(Reply::from(say(self.name)));
        client.respond(request)
    }

    fn close(&self) -> BoxFuture<'_, Result<()>> {
        self.closed.fetch_add(1, Ordering::SeqCst);
        Box::pin(std::future::ready(Ok(())))
    }
}

fn routes(names: &[&'static str]) -> SessionRoutesBuilder {
    let start = SessionRoutes::builder();
    let add = |all: SessionRoutesBuilder, name: &&'static str| all.route(*name, Named::new(name));
    names.iter().fold(start, add)
}

fn built(names: &[&'static str]) -> SessionRoutes {
    routes(names).build().unwrap()
}

fn agent_of(client: &SessionRoutes) -> ChatAgent {
    ChatAgent::builder(client.clone()).build().unwrap()
}

/// What the agent answers in this session.
async fn ask(client: &SessionRoutes, session: &Session) -> Result<String> {
    let agent = agent_of(client);
    let answer = in_time(agent.run("Hello").session(session)).await?;
    Ok(answer.text())
}

fn provider(client: Option<&Arc<dyn ChatClient>>) -> Option<&str> {
    client.map(|client| client.info().provider.as_ref())
}

#[test]
fn constructor_empty_routes_succeeds() {
    assert_eq!(built(&[]).names().count(), 0);
}

#[test]
fn constructor_whitespace_route_key_succeeds() {
    for name in ["", "  "] {
        let client = SessionRoutes::builder().route(name, Named::new("a"));
        let client = client.build().unwrap();
        assert_eq!(provider(client.client(name)), Some("provider-a"));
    }
}

#[test]
fn constructor_unknown_default_route_succeeds() {
    let client = routes(&["a"]).default_route("missing").build().unwrap();
    assert_eq!(client.active_route(&Session::new()).unwrap(), "missing");
}

#[test]
fn constructor_valid_routes_exposes_routes() {
    let client = built(&["a", "b"]);
    assert_eq!(client.names().collect::<Vec<_>>(), ["a", "b"]);
}

#[test]
fn constructor_copies_routes() {
    let routes = routes(&["a"]);
    let client = routes.clone().build().unwrap();
    let more = routes.route("b", Named::new("b")).build().unwrap();
    assert_eq!(client.names().collect::<Vec<_>>(), ["a"]);
    assert_eq!(more.names().count(), 2);
}

#[test]
fn get_active_route_new_session_returns_first_route() {
    let client = built(&["b", "a"]);
    assert_eq!(client.active_route(&Session::new()).unwrap(), "b");
}

#[test]
fn get_active_route_new_session_with_default_route_returns_configured_default() {
    let client = routes(&["a", "b"]).default_route("b").build().unwrap();
    assert_eq!(client.active_route(&Session::new()).unwrap(), "b");
}

#[test]
fn get_active_route_empty_routes_without_default_throws_invalid_operation_exception() {
    let error = built(&[]).active_route(&Session::new()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
}

#[test]
fn set_active_route_known_route_round_trips() {
    let (client, session) = (built(&["a", "b"]), Session::new());
    client.set_active_route(&session, "b").unwrap();
    assert_eq!(client.active_route(&session).unwrap(), "b");
}

#[test]
fn set_active_route_unknown_route_throws_argument_exception() {
    let (client, session) = (built(&["a", "b"]), Session::new());
    client.set_active_route(&session, "b").unwrap();
    let error = client.set_active_route(&session, "missing").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert_eq!(client.active_route(&session).unwrap(), "b");
}

#[test]
fn set_active_route_whitespace_route_with_client_succeeds() {
    let client = routes(&["a"]).route(" ", Named::new("blank"));
    let (client, session) = (client.build().unwrap(), Session::new());
    client.set_active_route(&session, " ").unwrap();
    assert_eq!(client.active_route(&session).unwrap(), " ");
}

#[test]
fn set_active_route_separate_sessions_are_independent() {
    let client = built(&["a", "b"]);
    let (first, second) = (Session::new(), Session::new());
    client.set_active_route(&first, "b").unwrap();
    assert_eq!(client.active_route(&first).unwrap(), "b");
    assert_eq!(client.active_route(&second).unwrap(), "a");
}

#[test]
fn set_active_route_survives_state_bag_serialization() {
    let (client, session) = (built(&["a", "b"]), Session::new());
    client.set_active_route(&session, "b").unwrap();
    assert_eq!(client.active_route(&restored(&session)).unwrap(), "b");
}

#[test]
fn state_key_custom_value_keeps_instances_independent() {
    let first = built(&["a", "b"]);
    let second = routes(&["a", "b"]).choice_name("other").build().unwrap();
    let session = Session::new();
    first.set_active_route(&session, "b").unwrap();
    assert_eq!(first.active_route(&session).unwrap(), "b");
    assert_eq!(second.active_route(&session).unwrap(), "a");
}
