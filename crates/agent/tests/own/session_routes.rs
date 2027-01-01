//! A client that gives each session its own model.

use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_agent::{ChatAgent, CurrentSession, SessionRoutes, child_values};
use agent_framework_core::types::{Error, ErrorKind, Message, Result};
use agent_framework_core::{
    AgentExt as _, BoxFuture, ChatClient, ChatOptions, ChatRequest, ChatStream, ClientInfo,
    Session, Tool, Values,
};
use agent_framework_testkit::{FakeClient, in_time, kinds, saved_history, say, tool};
use serde_json::{Value, json};
use tokio::time::timeout;

fn info_of(provider: &'static str) -> ClientInfo {
    ClientInfo {
        provider: provider.into(),
        model: Some(format!("{provider}-model")),
        ..ClientInfo::default()
    }
}

fn client(provider: &'static str) -> FakeClient {
    FakeClient::default().with_info(info_of(provider))
}

fn storing(provider: &'static str) -> FakeClient {
    client(provider).with_info(ClientInfo {
        stores_by_default: true,
        ..info_of(provider)
    })
}

fn two(first: &FakeClient, second: &FakeClient) -> SessionRoutes {
    let routes = SessionRoutes::builder().route("one", first.clone());
    routes.route("two", second.clone()).build().unwrap()
}

/// A tool can change the model of its own run: the next call goes to the other one, with the whole conversation.
#[tokio::test]
async fn a_change_counts_from_the_next_model_call_on() {
    let call = agent_framework_core::types::Content::function_call("c1", "think_hard", "{}");
    let small = client("small").then(agent_framework_testkit::answer(vec![call]));
    let large = client("large").then(say("Deep."));
    let (routes, session) = (two(&small, &large), Session::new());
    let (inner, own) = (routes.clone(), session.clone());
    let think = tool("think_hard", &[], move |_| {
        inner.set_active_route(&own, "two").unwrap();
        "ok".to_owned()
    });
    let agent = ChatAgent::builder(routes).tools(think).build().unwrap();
    let answer = in_time(agent.run("Hi").session(&session)).await.unwrap();
    assert_eq!(answer.text(), "Deep.");
    assert_eq!((small.calls(), large.calls()), (1, 1));
    let sent = large.requests().pop().unwrap();
    let sent = kinds(sent.messages.visible());
    assert_eq!(sent, ["text", "function_call", "function_result"]);
}

/// Each model gets the messages of the other one, and its own name for the model.
#[tokio::test]
async fn the_history_goes_with_the_session() {
    let (one, second) = (client("one"), client("two"));
    let (routes, session) = (two(&one, &second), Session::new());
    let agent = ChatAgent::builder(routes.clone()).build().unwrap();
    in_time(agent.run("First").session(&session)).await.unwrap();
    routes.set_active_route(&session, "two").unwrap();
    in_time(agent.run("Second").session(&session))
        .await
        .unwrap();
    let sent = second.requests().pop().unwrap();
    assert_eq!(sent.messages.visible().count(), 3);
    assert_eq!(sent.options.model, None);
    assert_eq!(saved_history(&session).len(), 4);
}

/// The program changes the default later. An old session stays with the model that it started with.
#[tokio::test]
async fn a_session_keeps_the_default_of_its_first_request() {
    let (one, second) = (client("one"), client("two"));
    let (routes, session) = (two(&one, &second), Session::new());
    let agent = ChatAgent::builder(routes.clone()).build().unwrap();
    in_time(agent.run("Hi").session(&session)).await.unwrap();
    let changed = routes.to_builder().default_route("two").build().unwrap();
    assert_eq!(changed.active_route(&session).unwrap(), "one");
    assert_eq!(changed.active_route(&Session::new()).unwrap(), "two");
}

#[test]
fn a_conversation_of_a_service_stays_with_the_service() {
    let routes = two(&storing("one"), &storing("two"));
    let routes = routes.to_builder().route("other model", storing("one"));
    let (routes, session) = (routes.build().unwrap(), Session::new());
    session.set_service_id(Some("resp_1".into()));
    let error = routes.set_active_route(&session, "two").unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    assert_eq!(routes.active_route(&session).unwrap(), "one");
    routes.set_active_route(&session, "other model").unwrap();
    session.set_service_id(None);
    routes.set_active_route(&session, "two").unwrap();
}

/// One service would keep the conversation, and nobody would keep it for the other one.
#[tokio::test]
async fn different_stores_need_the_option() {
    let (one, second) = (storing("one"), client("two"));
    let (routes, session) = (two(&one, &second), Session::new());
    let agent = ChatAgent::builder(routes.clone()).build().unwrap();
    let error = in_time(agent.run("Hi").session(&session)).await;
    assert!(error.unwrap_err().message().contains("`store`"));
    assert_eq!(one.calls(), 0);

    let options = ChatOptions {
        store: Some(false),
        ..ChatOptions::default()
    };
    let agent = agent.to_builder().options(&options).build().unwrap();
    in_time(agent.run("Hi").session(&session)).await.unwrap();
    routes.set_active_route(&session, "two").unwrap();
    in_time(agent.run("Again").session(&session)).await.unwrap();
    assert_eq!(
        second.requests().pop().unwrap().messages.visible().count(),
        3
    );
}

#[test]
fn different_names_in_the_session_are_refused() {
    let named = |provider, session_keys| {
        client(provider).with_info(ClientInfo {
            session_keys,
            ..info_of(provider)
        })
    };
    let build = |one, two| {
        let routes = SessionRoutes::builder().route("one", named("one", one));
        routes.route("two", named("two", two)).build()
    };
    let wide = build(&["x"], &["y", "x"]).unwrap();
    assert_eq!(wide.info().session_keys, ["y", "x"]);
    let error = build(&["x"], &["y"]).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
}

#[test]
fn facts_are_there_when_they_hold_for_all() {
    let same = two(&client("one"), &client("one"));
    assert_eq!(same.info().provider, "one");
    assert_eq!(same.info().model.as_deref(), Some("one-model"));
    let mixed = two(&client("one"), &client("two"));
    assert_eq!(mixed.info().provider, "");
    assert_eq!(mixed.info().model, None);
}

/// A caller cannot send a request into another session with a value of its own, and an agent below does not see the outer session.
#[tokio::test]
async fn the_session_of_a_run_comes_from_the_run() {
    let (one, second) = (client("one"), client("two"));
    let (routes, own, foreign) = (two(&one, &second), Session::new(), Session::new());
    routes.set_active_route(&foreign, "two").unwrap();
    let agent = ChatAgent::builder(routes).build().unwrap();
    let run = agent.run("Hi").value(CurrentSession(foreign.clone()));
    in_time(run.session(&own)).await.unwrap();
    assert_eq!((one.calls(), second.calls()), (1, 0));
    let run = agent.run("Hi").value(CurrentSession(foreign.clone()));
    assert!(in_time(run).await.is_err());
    let values = child_values(&Values::new().with(CurrentSession(foreign)));
    assert!(values.get::<CurrentSession>().is_none());
}

/// Two sessions work at the same time with one client.
#[tokio::test]
async fn sessions_do_not_disturb_each_other() {
    let (one, second) = (client("one"), client("two"));
    let (routes, first, other) = (two(&one, &second), Session::new(), Session::new());
    routes.set_active_route(&other, "two").unwrap();
    let agent = ChatAgent::builder(routes).build().unwrap();
    let both = tokio::join!(
        in_time(agent.run("A").session(&first)),
        in_time(agent.run("B").session(&other))
    );
    assert!(both.0.unwrap().text().ends_with('A'));
    assert!(both.1.unwrap().text().ends_with('B'));
    assert_eq!((one.calls(), second.calls()), (1, 1));
}

/// What another version wrote next to the name stays. A wrong form is an error and no panic.
#[test]
fn the_choice_of_another_version_is_read() {
    let (routes, session) = (two(&client("one"), &client("two")), Session::new());
    session.set("_session_routes", json!({"active_route": "one", "new": 1}));
    routes.set_active_route(&session, "two").unwrap();
    let kept: Option<Value> = session.get("_session_routes").unwrap();
    assert_eq!(kept, Some(json!({"active_route": "two", "new": 1})));
    session.set("_session_routes", json!("two"));
    assert!(routes.active_route(&session).is_err());
}

/// A model with a search, whose end fails.
struct Searching(ClientInfo, Arc<Mutex<u32>>);

impl ChatClient for Searching {
    fn info(&self) -> &ClientInfo {
        &self.0
    }

    fn respond(&self, _: ChatRequest) -> ChatStream {
        ChatStream::from_response(say("found"))
    }

    fn web_search_tool(&self) -> Option<Tool> {
        Some(tool("search", &[], |_| String::new()))
    }

    fn close(&self) -> BoxFuture<'_, Result<()>> {
        *self.1.lock().unwrap() += 1;
        let error = Error::new(ErrorKind::ChatClient, "The connection is gone.");
        Box::pin(std::future::ready(Err(error)))
    }
}

/// The tool of one service means nothing to another one.
#[test]
fn a_tool_of_the_service_needs_one_service() {
    let searching = || Searching(info_of("one"), Arc::default());
    let same = SessionRoutes::builder().route("a", searching());
    let same = same.route("b", client("one"));
    assert!(same.clone().build().unwrap().web_search_tool().is_some());
    let mixed = same.route("c", client("two")).build().unwrap();
    assert!(mixed.web_search_tool().is_none());
}

#[tokio::test]
async fn a_failed_end_does_not_leave_the_others_open() {
    let closed = Arc::new(Mutex::new(0));
    let one = Searching(info_of("one"), Arc::clone(&closed));
    let two = Searching(info_of("one"), Arc::clone(&closed));
    let routes = SessionRoutes::builder().route("a", one).route("b", two);
    let routes = routes.owns_clients(true).build().unwrap();
    assert!(routes.close().await.is_err());
    assert_eq!(*closed.lock().unwrap(), 2);
}

/// A client whose first end never comes.
#[derive(Clone)]
struct SlowEnd(FakeClient, Arc<AtomicU32>);

impl ChatClient for SlowEnd {
    fn info(&self) -> &ClientInfo {
        self.0.info()
    }

    fn respond(&self, request: ChatRequest) -> ChatStream {
        self.0.respond(request)
    }

    fn close(&self) -> BoxFuture<'_, Result<()>> {
        Box::pin(async move {
            if self.1.fetch_add(1, Ordering::SeqCst) == 0 {
                std::future::pending::<()>().await;
            }
            Ok(())
        })
    }
}

/// The caller can stop to wait for the end. The next end goes on where the first one was.
#[tokio::test]
async fn a_dropped_end_leaves_no_client_open() {
    let slow = || SlowEnd(client("one"), Arc::default());
    let ends = |client: &SlowEnd| client.1.load(Ordering::SeqCst);
    let (first, second) = (slow(), slow());
    second.1.store(1, Ordering::SeqCst);
    let routes = SessionRoutes::builder()
        .route("a", first.clone())
        .route("b", second.clone());
    let routes = routes.owns_clients(true).build().unwrap();
    let wait = Duration::from_millis(20);
    assert!(timeout(wait, routes.close()).await.is_err());
    let copy = routes.clone();
    in_time(copy.close()).await.unwrap();
    in_time(routes.close()).await.unwrap();
    assert_eq!((ends(&first), ends(&second)), (2, 2));

    let client = slow();
    let agent = ChatAgent::builder(client.clone()).build().unwrap();
    agent.open().await.unwrap();
    assert!(timeout(wait, agent.close()).await.is_err());
    in_time(agent.close()).await.unwrap();
    in_time(agent.close()).await.unwrap();
    assert_eq!(ends(&client), 2);
}

/// An agent of the program with its own loop gives the session itself.
#[tokio::test]
async fn a_request_with_the_session_works_without_a_chat_agent() {
    let routes = two(&client("one"), &client("two"));
    let mut request = ChatRequest::new(vec![Message::user("Hi")], ChatOptions::default());
    request.call.values = Values::new().with(CurrentSession(Session::new()));
    assert!(in_time(routes.respond(request).finish()).await.is_ok());
    assert!(format!("{routes:?}").contains("one"));
}
