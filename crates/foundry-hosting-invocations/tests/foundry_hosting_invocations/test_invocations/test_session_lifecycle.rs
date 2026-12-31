//! Which session a turn gets, and when it is saved.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{Content, Error, ErrorKind, Message};
use agent_framework_core::{BoxFuture, Session};
use agent_framework_foundry_hosting::{
    AgentSource, CallId, FoundrySessions, HostConfig, MemoryStateStores, RequestContext,
    SessionStores, StateStore, StateStores, StoreResult, session_key,
};
use agent_framework_foundry_hosting_invocations::InvocationsHost;
use agent_framework_testkit::{
    Act, ActingAgent, FakeClient, Logs, Reply, answer, say, text_updates, tool,
};
use serde_json::json;

use super::host;
use crate::support::sessions::Sessions;
use crate::support::{Caller, Reader, delta, events, local, until};

/// Writes down the names of the opened stores.
#[derive(Clone, Default)]
struct Names {
    inner: MemoryStateStores,
    names: Arc<std::sync::Mutex<Vec<String>>>,
}

impl StateStores for Names {
    fn open<'a>(
        &'a self,
        name: &'a str,
        call: Option<&'a CallId>,
    ) -> BoxFuture<'a, StoreResult<Arc<dyn StateStore>>> {
        self.names.lock().unwrap().push(name.to_owned());
        self.inner.open(name, call)
    }
}

async fn read(stores: &FoundrySessions, id: &str) -> Option<Session> {
    let store = stores.for_request(None, &RequestContext::default());
    store.load(&session_key(None, id).unwrap()).await.unwrap()
}

async fn write(stores: &FoundrySessions, id: &str, session: &Session) {
    let store = stores.for_request(None, &RequestContext::default());
    let key = session_key(None, id).unwrap();
    store.save(&key, session).await.unwrap();
}

fn runs(session: &Session) -> u64 {
    session.get("runs").unwrap().unwrap_or_default()
}

/// The runs of the session that the last run got.
fn last_runs(agent: &ActingAgent) -> u64 {
    let requests = agent.requests();
    runs(requests.last().unwrap().session.as_ref().unwrap())
}

#[tokio::test]
async fn test_default_invocations_keys_do_not_collide_with_responses_keys_in_the_shared_store() {
    let agent = ActingAgent::saying("ok");
    let state = Names::default();
    let host = InvocationsHost::new(AgentSource::new(agent.clone()).unwrap());
    let caller = Caller::local(host.state(Arc::new(state.clone())));
    caller.say("one", false).await.text();
    assert_eq!(
        state.names.lock().unwrap().join(" "),
        "agent_sessions agent_sessions"
    );
    // The Responses host uses the same store. Its conversation with this id is another item.
    let sessions = FoundrySessions::new(Arc::new(state));
    assert!(read(&sessions, "session").await.is_none());
    let other = Session::with_id("responses-session");
    other.set("protocol", "responses".to_owned());
    write(&sessions, "session", &other).await;
    caller.say("two", false).await.text();
    assert_eq!(last_runs(&agent), 2);
    let kept = read(&sessions, "session").await.unwrap();
    assert_eq!(kept.id(), "responses-session");
    assert!(!kept.contains("runs"));
    let own = read(&sessions, "invocations/session").await.unwrap();
    assert_eq!((own.id(), runs(&own)), ("session", 2));
}

#[tokio::test]
async fn test_supplied_provider_keeps_unprefixed_keys_and_its_store_name() {
    let state = Names::default();
    let sessions = FoundrySessions::new(Arc::new(state.clone()));
    let sessions = sessions.with_name("invocation_sessions").unwrap();
    let earlier = Session::with_id("session");
    earlier.set("runs", 4_u64);
    write(&sessions, "session", &earlier).await;
    let agent = ActingAgent::saying("ok");
    let host = InvocationsHost::new(AgentSource::new(agent.clone()).unwrap());
    let caller = Caller::local(host.sessions(Arc::new(sessions.clone())));
    caller.say("next", false).await.text();
    let names = state.names.lock().unwrap().clone();
    assert!(names.iter().all(|name| name == "invocation_sessions"));
    assert_eq!(last_runs(&agent), 5);
    assert!(read(&sessions, "invocations/session").await.is_none());
}

#[tokio::test]
async fn test_default_hosted_invocations_isolate_sandboxes_and_users() {
    for (is_stream, is_supplied) in [(false, false), (false, true), (true, false), (true, true)] {
        let agent = ActingAgent::streaming(&["ok"]);
        let state = Names::default();
        let people = [
            ("sandbox-a", "user-1"),
            ("sandbox-b", "user-1"),
            ("sandbox-a", "user-2"),
        ];
        for round in 1..=2 {
            for (sandbox, user) in people {
                let host = InvocationsHost::new(AgentSource::new(agent.clone()).unwrap());
                let state = Arc::new(state.clone());
                let host = if is_supplied {
                    let sessions = FoundrySessions::new(state);
                    host.sessions(Arc::new(sessions.with_name("custom_sessions").unwrap()))
                } else {
                    host.state(state)
                };
                let caller = Caller::hosted(host).with_session(sandbox);
                let caller = caller.as_user(user, &format!("call-{round}"));
                assert_eq!(caller.say("next", is_stream).await.text(), "ok");
                assert_eq!(last_runs(&agent), round);
            }
        }
        let mut names = state.names.lock().unwrap().clone();
        assert_eq!(names.len(), 12);
        names.sort();
        names.dedup();
        assert_eq!(names.len(), people.len());
        let root = if is_supplied {
            "custom_sessions/v2/"
        } else {
            "agent_sessions/v2/"
        };
        for name in names {
            assert!(name.starts_with(root) && name.len() <= 128, "{name}");
            assert!(
                !name.contains("sandbox") && !name.contains("user"),
                "{name}"
            );
        }
    }
}

/// A caller that leaves, once after a text and once in a silent stream.
#[tokio::test]
async fn test_disconnect_closes_stream_before_session_save() {
    for keep_alive in [false, true] {
        let first = if keep_alive {
            Vec::new()
        } else {
            text_updates("msg-1", &["first"])
        };
        let agent = ActingAgent::new(Act::Wait(first));
        let sessions = Sessions::default();
        let config = HostConfig {
            silence: keep_alive.then_some(Duration::from_millis(20)),
            ..local()
        };
        let caller = Caller::new(host(&agent, &sessions), config);
        let body = json!({"messages": "hello", "stream": true});
        let mut reader = Reader::new(caller.open(&body).await);
        let part = reader.next().await.unwrap();
        if keep_alive {
            assert_eq!(part, ": still here\n\n");
        } else {
            assert_eq!(events(&part), [delta("first")]);
        }
        agent.until_open(1).await;
        assert_eq!(sessions.saved().len(), 0);
        drop(reader);
        until(|| sessions.state("session", "runs") == Some(json!(1))).await;
        // The run ended before the save.
        assert_eq!(agent.open_runs(), 0);
        assert_eq!(sessions.saved().len(), 1);
    }
}

#[tokio::test]
async fn test_function_history_is_restored_without_reexecuting_completed_tool() {
    for is_stream in [false, true] {
        let count = Arc::new(AtomicUsize::new(0));
        let executed = Arc::clone(&count);
        let remember = tool("remember", &[], move |_| {
            executed.fetch_add(1, Ordering::SeqCst);
            "remembered".to_owned()
        });
        let client = FakeClient::new([
            Reply::from(answer(vec![Content::function_call(
                "call-1", "remember", "{}",
            )])),
            say("ok").into(),
            say("ok").into(),
        ]);
        let state = MemoryStateStores::new();
        for text in ["first", "second"] {
            // Each turn has its own process: only the store connects them.
            let agent = ChatAgent::builder(client.clone()).tools([remember.clone()]);
            let source = AgentSource::new(agent.build().unwrap()).unwrap();
            let host = InvocationsHost::new(source).state(Arc::new(state.clone()));
            assert_eq!(Caller::local(host).say(text, is_stream).await.text(), "ok");
        }
        assert_eq!(count.load(Ordering::SeqCst), 1);
        let requests = client.requests();
        assert_eq!(requests.len(), 3);
        let last: Vec<Message> = requests[2].messages.visible().cloned().collect();
        let kinds = agent_framework_testkit::kinds(&last);
        let number = |kind: &str| kinds.iter().filter(|known| **known == kind).count();
        assert_eq!((number("function_call"), number("function_result")), (1, 1));
        assert_eq!(last.first().unwrap().text(), "first");
        assert_eq!(last.last().unwrap().text(), "second");
    }
}

#[tokio::test]
async fn test_custom_store_can_restore_a_different_session_id() {
    let sessions = Sessions::default();
    sessions.put("session", &Session::with_id("different"));
    let agent = ActingAgent::saying("ok");
    let caller = Caller::local(host(&agent, &sessions));
    caller.say("hello", false).await.text();
    let requests = agent.requests();
    assert_eq!(requests[0].session.as_ref().unwrap().id(), "different");
    assert_eq!(sessions.loads(), ["session"]);
    let saved = sessions.saved();
    assert_eq!(saved.len(), 1);
    assert_eq!(saved[0].0, "session");
}

#[tokio::test]
async fn test_unconsumed_stream_and_invalid_input_do_not_access_storage() {
    let (agent, sessions) = (ActingAgent::streaming(&["hello"]), Sessions::default());
    let caller = Caller::local(host(&agent, &sessions));
    let response = caller
        .open(&json!({"messages": "hello", "stream": true}))
        .await;
    let invalid = caller.send(&json!({})).await;
    assert_eq!(invalid.status, 400);
    drop(response);
    tokio::time::sleep(Duration::from_millis(20)).await;
    assert_eq!(sessions.contexts().len(), 0);
    assert_eq!(agent.requests().len(), 0);
}

#[tokio::test]
async fn test_storage_and_agent_errors_are_not_successful_responses() {
    let error = |text: &str| Error::new(ErrorKind::Storage, text);
    for is_stream in [false, true] {
        for failure in ["load", "save", "run", "run_and_save"] {
            let logs = Logs::start();
            let sessions = Sessions::default();
            if failure == "load" {
                sessions.fail_load(error("load failed"));
            }
            if failure.contains("save") {
                sessions.fail_save(Some(error("save failed")));
            }
            let agent = if failure.contains("run") {
                ActingAgent::new(Act::Break(Vec::new(), error("run failed")))
            } else {
                ActingAgent::streaming(&["ok"])
            };
            let caller = Caller::local(host(&agent, &sessions));
            let reply = caller.say("hello", is_stream).await;
            reply.assert_broken();
            if is_stream {
                let events = reply.events();
                let deltas = if failure == "save" {
                    vec![delta("ok")]
                } else {
                    Vec::new()
                };
                assert_eq!(events[..events.len() - 1], deltas);
            }
            let logs = logs.texts().join("\n");
            if failure == "load" {
                assert!(agent.requests().is_empty() && sessions.saved().is_empty());
                assert!(logs.contains("Failed to load invocation session"));
            } else {
                assert_eq!(sessions.saved()[0].1["state"]["runs"], 1);
            }
            let is_unsaved = logs.contains("Failed to persist invocation session");
            assert_eq!(is_unsaved, failure.contains("save"));
            assert!(!logs.contains("load failed") && !logs.contains("save failed"));
        }
    }
}

/// A server drops the work of a request when its caller leaves.
#[tokio::test]
async fn test_cancellation_preserves_state_and_cancellation_signal() {
    for fail_save in [false, true] {
        let logs = Logs::start();
        let sessions = Sessions::default();
        if fail_save {
            sessions.fail_save(Some(Error::new(ErrorKind::Storage, "save failed")));
        }
        let agent = ActingAgent::new(Act::Wait(Vec::new()));
        let caller = Caller::local(host(&agent, &sessions));
        let request = tokio::spawn(async move { caller.say("hello", false).await });
        agent.until_open(1).await;
        request.abort();
        assert!(request.await.unwrap_err().is_cancelled());
        until(|| !sessions.saved().is_empty()).await;
        assert_eq!(sessions.saved()[0].1["state"]["runs"], 1);
        tokio::time::sleep(Duration::from_millis(20)).await;
        let logs = logs.texts().join("\n");
        assert_eq!(
            logs.contains("Failed to persist invocation session"),
            fail_save
        );
        assert_eq!(agent.open_runs(), 0);
    }
}
