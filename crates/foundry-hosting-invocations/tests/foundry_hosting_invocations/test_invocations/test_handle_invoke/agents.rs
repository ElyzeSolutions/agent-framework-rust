//! A new agent for each request.

use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_foundry_hosting::AgentSource;
use agent_framework_foundry_hosting_invocations::{InvocationRequest, InvocationsHost};
use agent_framework_testkit::{Act, ActingAgent, text_updates};
use serde_json::{Value, json};

use super::super::factory;
use super::session;
use crate::support::sessions::Sessions;
use crate::support::{Caller, Reader, delta, events, until};

type Made = Arc<Mutex<Vec<ActingAgent>>>;

/// Each agent says which one it is.
fn numbered(made: &Made, seen: &Arc<Mutex<Vec<Value>>>) -> InvocationsHost {
    let (made, seen) = (Arc::clone(made), Arc::clone(seen));
    let source = AgentSource::from_factory(move |request: Arc<InvocationRequest>| {
        let (made, seen) = (Arc::clone(&made), Arc::clone(&seen));
        async move {
            seen.lock().unwrap().push(request.json()?);
            assert_eq!(request.headers["x-application-context"], "current-request");
            let mut made = made.lock().unwrap();
            let name = format!("agent-{}", made.len() + 1);
            made.push(ActingAgent::streaming(&[&name]));
            Ok(made.last().unwrap().clone())
        }
    });
    InvocationsHost::new(source).sessions(Arc::new(Sessions::default()))
}

#[tokio::test]
async fn test_agent_callable_is_resolved_for_each_request() {
    let (made, seen) = (Made::default(), Arc::default());
    let caller = Caller::local(numbered(&made, &seen));
    let caller = caller.with_header("x-application-context", "current-request");
    assert_eq!(caller.say("one", false).await.text(), "agent-1");
    assert_eq!(caller.say("two", false).await.text(), "agent-2");
    let made = made.lock().unwrap().clone();
    let ids = [session(&made[0], 0), session(&made[1], 0)];
    assert_eq!(ids[0].id(), ids[1].id());
    // Two sessions of the program, with the same id.
    ids[0].set("only", true);
    assert!(!ids[1].contains("only"));
}

#[tokio::test]
async fn test_agent_factory_receives_request_after_parsing() {
    for is_stream in [false, true] {
        let (made, seen) = (Made::default(), Arc::default());
        let caller = Caller::local(numbered(&made, &seen));
        let caller = caller.with_header("x-application-context", "current-request");
        // The parser refuses this one, so nobody makes an agent for it.
        assert_eq!(caller.send(&json!({})).await.status, 400);
        for text in ["first", "second"] {
            caller.say(text, is_stream).await.text();
        }
        let bodies = ["first", "second"].map(|it| json!({"messages": it, "stream": is_stream}));
        assert_eq!(*seen.lock().unwrap(), bodies);
        assert_eq!(made.lock().unwrap().len(), 2);
    }
}

#[tokio::test]
async fn test_factory_type_error_is_not_retried_without_request() {
    for is_stream in [false, true] {
        let calls = Arc::new(Mutex::new(0));
        let count = Arc::clone(&calls);
        let source = AgentSource::from_factory(move |_: Arc<InvocationRequest>| {
            *count.lock().unwrap() += 1;
            let error = Error::new(ErrorKind::Agent, "factory construction failed");
            async { Err::<ActingAgent, _>(error) }
        });
        let host = InvocationsHost::new(source).sessions(Arc::new(Sessions::default()));
        let reply = Caller::local(host).say("test", is_stream).await;
        reply.assert_unprepared();
        assert!(!is_stream || reply.events().len() == 1);
        assert_eq!(*calls.lock().unwrap(), 1);
    }
}

/// The agent of a request is dropped with its run. In Python it is left with `__aexit__`.
#[tokio::test]
async fn test_factory_agent_context_lifetime_non_streaming() {
    let agent = Arc::new(());
    let seen = Arc::clone(&agent);
    let host = holding(ActingAgent::saying("ok"), &seen);
    let caller = Caller::local(host);
    let before = Arc::strong_count(&agent);
    assert_eq!(caller.say("one", false).await.text(), "ok");
    until(|| Arc::strong_count(&agent) == before).await;
}

#[tokio::test]
async fn test_factory_agent_context_lifetime_until_stream_closes() {
    let agent = Arc::new(());
    let scripted = ActingAgent::new(Act::Wait(text_updates("msg-1", &["one"])));
    let caller = Caller::local(holding(scripted.clone(), &agent));
    let before = Arc::strong_count(&agent);
    let body = json!({"messages": "one", "stream": true});
    let mut reader = Reader::new(caller.open(&body).await);
    assert_eq!(events(&reader.next().await.unwrap()), [delta("one")]);
    assert_eq!(Arc::strong_count(&agent), before + 1);
    drop(reader);
    until(|| Arc::strong_count(&agent) == before).await;
    assert_eq!(scripted.open_runs(), 0);
}

/// A host whose agents hold this value.
fn holding(agent: ActingAgent, value: &Arc<()>) -> InvocationsHost {
    let value = Arc::clone(value);
    let source = AgentSource::from_factory(move |_: Arc<InvocationRequest>| {
        let agent = Holding(agent.clone(), Arc::clone(&value));
        async move { Ok(agent) }
    });
    InvocationsHost::new(source).sessions(Arc::new(Sessions::default()))
}

struct Holding(
    ActingAgent,
    #[expect(dead_code, reason = "the test counts it")] Arc<()>,
);

impl agent_framework_core::Agent for Holding {
    fn info(&self) -> &agent_framework_core::AgentInfo {
        self.0.info()
    }

    fn respond(
        &self,
        request: agent_framework_core::RunRequest,
    ) -> agent_framework_core::AgentStream {
        self.0.respond(request)
    }
}

/// The host uses one agent again and again. It never ends it.
#[tokio::test]
async fn test_instance_context_lifetime_remains_caller_owned() {
    let agent = ActingAgent::saying("ok");
    let caller = Caller::local(factory(&agent, &Sessions::default()));
    caller.say("one", false).await.text();
    drop(caller);
    assert_eq!(agent.requests().len(), 1);
    assert_eq!(agent.open_runs(), 0);
}
