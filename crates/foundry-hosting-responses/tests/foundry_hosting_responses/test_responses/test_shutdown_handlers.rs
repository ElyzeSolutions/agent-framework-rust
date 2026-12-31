//! What a server does at its end.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_foundry_hosting::{FoundryServer, HostConfig};
use agent_framework_testkit::in_time;

use crate::support::sessions::Sessions;
use crate::support::{Caller, host, local, says};

type Steps = Arc<Mutex<Vec<&'static str>>>;

#[tokio::test]
async fn test_handlers_chain_with_sdk_drain_and_agent_cleanup() {
    let steps = Steps::default();
    let step = |name| {
        let steps = Arc::clone(&steps);
        move || async move {
            steps.lock().unwrap().push(name);
            Ok(())
        }
    };
    let first = Arc::clone(&steps);
    let server = FoundryServer::from(local())
        .on_cleanup(step("cleanup"))
        .with(host(&says("hi")))
        .unwrap()
        .on_drain(step("drain"))
        .on_shutdown(move || async move {
            first.lock().unwrap().push("on_shutdown");
            Err(Error::new(ErrorKind::Other, "hook failed"))
        })
        .on_shutdown(step("registered"));
    let (router, end) = server.into_parts();
    Caller::of_router(router)
        .say("hello", false)
        .await
        .complete();
    in_time(end).await;
    let expected = ["drain", "on_shutdown", "registered", "cleanup"];
    assert_eq!(*steps.lock().unwrap(), expected);
}

/// The service gives a server only some seconds. The cleanup has its place also when a step before it hangs.
#[tokio::test]
async fn test_cleanup_runs_when_shutdown_is_cancelled() {
    let steps = Steps::default();
    let cleanup = Arc::clone(&steps);
    let config = HostConfig {
        shutdown_timeout: Duration::from_millis(100),
        ..local()
    };
    let server = FoundryServer::from(config)
        .on_drain(std::future::pending)
        .on_cleanup(move || async move {
            cleanup.lock().unwrap().push("cleanup");
            Ok(())
        });
    in_time(server.into_parts().1).await;
    assert_eq!(*steps.lock().unwrap(), ["cleanup"]);
}

/// A store has no end of its own: the last user drops it. A store of the program lives on.
#[tokio::test]
async fn test_closes_only_the_default_session_store_provider() {
    let sessions = Arc::new(Sessions::default());
    let host = host(&says("hi")).sessions(Arc::clone(&sessions) as _);
    let (router, end) = FoundryServer::from(local())
        .with(host)
        .unwrap()
        .into_parts();
    let caller = Caller::of_router(router);
    let reply = caller.say("hello", false).await;
    drop(caller);
    in_time(end).await;
    assert_eq!(Arc::strong_count(&sessions), 1);
    assert!(sessions.get(&reply.id()).is_some());
}
