//! `TestAgentState`

use std::collections::HashSet;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_agent::{MemorySessionStore, SessionKey, SessionStore};
use agent_framework_core::types::Result;
use agent_framework_core::{Agent, BoxFuture, Session};
use agent_framework_hosting::AgentState;
use agent_framework_telemetry::LoggedAgent;
use agent_framework_testkit::{ActingAgent, Logs, in_time};
use agent_framework_workflows::{FunctionWorkflow, RunContext};
use futures_util::future::join_all;

use crate::workflows::echo;

/// Remembers the calls. Each one gives way to the other tasks first.
#[derive(Default)]
struct RecordingStore {
    inner: MemorySessionStore,
    loads: Mutex<Vec<String>>,
    saves: Mutex<Vec<String>>,
}

impl RecordingStore {
    fn saves(&self) -> Vec<String> {
        self.saves.lock().unwrap().clone()
    }
}

impl SessionStore for RecordingStore {
    fn load<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<Option<Session>>> {
        self.loads.lock().unwrap().push(key.session_id().to_owned());
        Box::pin(async {
            tokio::task::yield_now().await;
            self.inner.load(key).await
        })
    }

    fn save<'a>(&'a self, key: &'a SessionKey, session: &'a Session) -> BoxFuture<'a, Result<()>> {
        self.saves.lock().unwrap().push(key.session_id().to_owned());
        Box::pin(async {
            tokio::task::yield_now().await;
            self.inner.save(key, session).await
        })
    }

    fn delete<'a>(&'a self, key: &'a SessionKey) -> BoxFuture<'a, Result<()>> {
        self.inner.delete(key)
    }
}

fn key(id: &str) -> SessionKey {
    SessionKey::new(id).unwrap()
}

fn agent() -> ActingAgent {
    ActingAgent::saying("ok")
}

fn recorded() -> (AgentState, Arc<RecordingStore>) {
    let store = Arc::new(RecordingStore::default());
    let shared: Arc<dyn SessionStore> = Arc::<RecordingStore>::clone(&store);
    (AgentState::new(agent()).sessions(shared), store)
}

/// A factory that counts its calls.
fn counted(
    calls: &Arc<AtomicUsize>,
) -> impl Fn() -> std::future::Ready<Result<ActingAgent>> + use<> {
    let calls = Arc::clone(calls);
    move || {
        calls.fetch_add(1, Ordering::SeqCst);
        std::future::ready(Ok(agent()))
    }
}

#[tokio::test]
async fn test_default_session_store_is_fresh_in_memory_store() {
    let agent: Arc<dyn Agent> = Arc::new(agent());
    let state = AgentState::from_shared(Arc::clone(&agent));
    let other = AgentState::from_shared(Arc::clone(&agent));

    assert!(Arc::ptr_eq(&state.agent().await.unwrap(), &agent));
    state.session(&key("a")).await.unwrap();
    let store = state.session_store();
    assert!(store.load(&key("a")).await.unwrap().is_some());
    let store = other.session_store();
    assert!(store.load(&key("a")).await.unwrap().is_none());
}

#[test]
fn test_accepts_session_store_instance() {
    let store: Arc<dyn SessionStore> = Arc::new(MemorySessionStore::new());
    let state = AgentState::new(agent()).sessions(Arc::clone(&store));

    assert!(Arc::ptr_eq(state.session_store(), &store));
}

#[tokio::test]
async fn test_callable_target_cached_by_default() {
    let calls = Arc::default();
    let state = AgentState::from_factory("a", counted(&calls));

    let first = state.agent().await.unwrap();
    let second = state.agent().await.unwrap();

    assert!(Arc::ptr_eq(&first, &second));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn test_callable_target_cache_can_be_disabled() {
    let calls = Arc::default();
    let state = AgentState::from_factory_each_time("a", counted(&calls));

    let first = state.agent().await.unwrap();
    let second = state.agent().await.unwrap();

    assert!(!Arc::ptr_eq(&first, &second));
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn test_async_callable_target() {
    let state = AgentState::from_factory("a", || async {
        tokio::task::yield_now().await;
        Ok(agent())
    });

    let made = state.agent().await.unwrap();
    assert_eq!(made.info(), agent().info());
}

#[tokio::test]
async fn test_bare_awaitable_target_is_awaited_once_for_concurrent_callers() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let state = AgentState::from_factory("a", move || {
        counter.fetch_add(1, Ordering::SeqCst);
        async {
            tokio::task::yield_now().await;
            Ok(agent())
        }
    });

    let (first, second) = tokio::join!(state.agent(), state.agent());

    assert!(Arc::ptr_eq(&first.unwrap(), &second.unwrap()));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn test_get_or_create_session_creates_and_stores_once() {
    let (state, store) = recorded();

    let first = state.session(&key("session-1")).await.unwrap();
    let second = state.session(&key("session-1")).await.unwrap();

    first.set("mark", true);
    assert!(!second.contains("mark"));
    assert_eq!(first.id(), "session-1");
    assert_eq!(second.id(), "session-1");
    assert_eq!(store.saves(), ["session-1"]);
}

#[tokio::test]
async fn test_get_or_create_session_passes_opaque_id_to_store() {
    for id in [
        "two words",
        "tenant/user",
        "tenant:conversation",
        "' OR 1=1 --",
    ] {
        let (state, store) = recorded();

        let session = state.session(&key(id)).await.unwrap();

        assert_eq!(session.id(), id);
        assert_eq!(store.saves(), [id]);
        assert_eq!(*store.loads.lock().unwrap(), [id]);
    }
}

#[test]
fn test_get_or_create_session_rejects_empty_id() {
    // A key without an id cannot be made, so no session is made either.
    let error = SessionKey::new("").unwrap_err();
    assert!(error.message().contains("non-empty"));
}

#[tokio::test]
async fn test_get_or_create_session_creates_once_for_concurrent_callers() {
    let (state, store) = recorded();
    let key = key("session-1");

    let sessions = in_time(join_all((0..20).map(|_| state.session(&key)))).await;

    let sessions: Vec<_> = sessions.into_iter().map(Result::unwrap).collect();
    for (at, session) in sessions.iter().enumerate() {
        session.set("mark", at);
    }
    let marks = sessions.iter().map(|session| session.get("mark").unwrap());
    let marks: HashSet<Option<usize>> = marks.collect();
    assert_eq!(marks.len(), 20);
    assert!(sessions.iter().all(|session| session.id() == "session-1"));
    assert_eq!(store.saves().len(), 1);
}

#[tokio::test]
async fn test_get_or_create_session_does_not_retain_locks_for_completed_sessions() {
    let (state, store) = recorded();

    for at in 0..1000 {
        let key = key(&format!("session-{at}"));
        state.session(&key).await.unwrap();
        store.delete(&key).await.unwrap();
    }

    assert_eq!(state.busy_sessions(), 0);
}

#[tokio::test]
async fn test_get_or_create_session_reuses_a_session_set_on_the_state() {
    let (state, store) = recorded();
    let known = Session::with_id("session-1");
    state.set_session(&key("session-1"), &known).await.unwrap();

    let session = state.session(&key("session-1")).await.unwrap();

    session.set("mark", true);
    assert!(!known.contains("mark"));
    assert_eq!(session.id(), known.id());
    assert_eq!(store.saves().len(), 1);
}

fn is_refused(result: Result<Arc<dyn Agent>>) {
    let error = result.err().unwrap();
    let text = error.to_string();
    assert!(
        text.contains("keeps the state of its conversation"),
        "{text}"
    );
}

/// A graph and a function as agents.
fn workflow_agents() -> [Arc<dyn Agent>; 2] {
    let graph = echo().unwrap().as_agent().build().unwrap();
    let function = async |text: String, _: RunContext| Ok(text);
    let function = FunctionWorkflow::builder("echo", function).build();
    [
        Arc::new(graph),
        Arc::new(function.as_agent().build().unwrap()),
    ]
}

/// The type of an agent does not say that it is a workflow, so the first use refuses it.
#[tokio::test]
async fn test_rejects_workflow_agent_instance() {
    for agent in workflow_agents() {
        let logs = Logs::start();
        is_refused(AgentState::from_shared(Arc::clone(&agent)).agent().await);
        assert!(logs.texts().join(" ").contains("WorkflowState"));
        // A wrapper does not hide it.
        is_refused(
            AgentState::new(LoggedAgent::from_shared(agent))
                .agent()
                .await,
        );
    }
}

/// A new one for each request shares nothing, so it is allowed. Python refuses it, too.
#[tokio::test]
async fn test_rejects_workflow_agent_from_factory() {
    let once = AgentState::from_factory("flow", async || {
        echo().and_then(|flow| flow.as_agent().build())
    });
    is_refused(once.agent().await);
    let each = AgentState::from_factory_each_time("flow", async || {
        echo().and_then(|flow| flow.as_agent().build())
    });
    let (first, second) = (each.agent().await.unwrap(), each.agent().await.unwrap());
    assert!(!Arc::ptr_eq(&first, &second));
}
