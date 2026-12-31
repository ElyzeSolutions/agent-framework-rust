//! .NET tests the place where it keeps what a request made. Here this place is `AgentState`, which makes an agent on the first request.

use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use agent_framework_core::Agent;
use agent_framework_core::types::{Error, ErrorKind, Result};
use agent_framework_hosting::AgentState;
use agent_framework_testkit::{ScriptedAgent, in_time};
use tokio::sync::Semaphore;

/// Counts its calls. The first ones fail. Each call waits for the gate.
struct Factory {
    calls: AtomicUsize,
    fails: usize,
    gate: Semaphore,
}

impl Factory {
    fn new(fails: usize) -> (Arc<Self>, AgentState) {
        let factory = Arc::new(Self {
            calls: AtomicUsize::new(0),
            fails,
            gate: Semaphore::new(0),
        });
        let inner = Arc::clone(&factory);
        let state = AgentState::from_factory("agent", move || Arc::clone(&inner).make());
        (factory, state)
    }

    async fn make(self: Arc<Self>) -> Result<ScriptedAgent> {
        let call = self.calls.fetch_add(1, Ordering::SeqCst);
        self.gate.acquire().await.unwrap().forget();
        if call < self.fails {
            return Err(Error::new(ErrorKind::Agent, "The first attempt failed."));
        }
        Ok(ScriptedAgent::saying("Ok"))
    }

    async fn until_calls(&self, count: usize) {
        in_time(async {
            while self.calls.load(Ordering::SeqCst) < count {
                tokio::task::yield_now().await;
            }
        })
        .await;
    }
}

type Made = tokio::task::JoinHandle<Result<Arc<dyn Agent>>>;

fn ask(state: &AgentState) -> Made {
    let state = state.clone();
    tokio::spawn(async move { state.agent().await })
}

async fn agent(made: Made) -> Arc<dyn Agent> {
    in_time(made).await.unwrap().unwrap()
}

#[tokio::test]
async fn get_or_create_atomic_async_failed_owner_does_not_split_queued_callers_async() {
    let (factory, state) = Factory::new(1);
    let owner = ask(&state);
    factory.until_calls(1).await;
    let queued = ask(&state);
    factory.gate.add_permits(1);
    assert!(in_time(owner).await.unwrap().is_err());
    factory.until_calls(2).await;
    let new = ask(&state);
    tokio::time::sleep(Duration::from_millis(5)).await;
    assert_eq!(factory.calls.load(Ordering::SeqCst), 2);
    factory.gate.add_permits(1);
    assert!(Arc::ptr_eq(&agent(queued).await, &agent(new).await));
    assert_eq!(factory.calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn get_or_create_atomic_async_canceled_waiter_does_not_release_active_factory_async() {
    let (factory, state) = Factory::new(0);
    let owner = ask(&state);
    factory.until_calls(1).await;
    let gone = ask(&state);
    tokio::task::yield_now().await;
    gone.abort();
    assert!(gone.await.is_err_and(|error| error.is_cancelled()));
    let healthy = ask(&state);
    tokio::time::sleep(Duration::from_millis(5)).await;
    assert_eq!(factory.calls.load(Ordering::SeqCst), 1);
    factory.gate.add_permits(1);
    assert!(Arc::ptr_eq(&agent(owner).await, &agent(healthy).await));
    assert_eq!(factory.calls.load(Ordering::SeqCst), 1);
}

#[tokio::test]
async fn get_or_create_atomic_async_factory_sets_value_then_throws_does_not_cache_partial_value_async()
 {
    let (factory, state) = Factory::new(1);
    factory.gate.add_permits(2);
    assert!(state.agent().await.is_err());
    assert!(state.agent().await.is_ok());
    assert_eq!(factory.calls.load(Ordering::SeqCst), 2);
}

#[tokio::test]
async fn get_or_create_atomic_async_completed_call_does_not_retain_cache() {
    for is_cancelled in [false, true] {
        let (factory, state) = Factory::new(0);
        let call = ask(&state);
        factory.until_calls(1).await;
        if is_cancelled {
            call.abort();
            assert!(call.await.is_err());
        } else {
            factory.gate.add_permits(1);
            agent(call).await;
        }
        drop(state);
        // Only the test holds the factory now.
        assert_eq!(Arc::strong_count(&factory), 1);
    }
}
