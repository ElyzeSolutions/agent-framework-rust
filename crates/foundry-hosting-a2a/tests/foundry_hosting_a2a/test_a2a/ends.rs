//! Tasks that somebody cancels, and the end of the process.

use std::sync::Arc;
use std::time::Duration;

use agent_framework_a2a::server::InMemoryTaskStore;
use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_foundry_hosting::HostConfig;
use agent_framework_testkit::{Act, ScriptedAgent, in_time, text_updates};
use serde_json::json;

use crate::support::server::Site;
use crate::support::sessions::Sessions;
use crate::support::stores::{Delayed, Recording};
use crate::support::{Caller, answer, at_once, beside, host, local, on, state, text};

const NOT_HERE: &str = "Only the replica running this task can cancel it.";

#[tokio::test]
async fn test_cancelled_task_stays_cancelled_and_frees_its_context() {
    let agent = ScriptedAgent::new(Act::Wait(Vec::new()));
    let agent = agent.then(Act::Stream(text_updates("m1", &["next"])));
    let (sessions, store) = (Sessions::default(), Recording::default());
    let host = host(agent.clone()).state(Arc::new(store.clone()));
    let caller = Caller::local(host.sessions(Arc::new(sessions.clone())));
    let task = caller.with_call("call-start").begin(text("hi")).await;
    agent.until_open(1).await;
    let error = Error::new(ErrorKind::Storage, "session persistence failed");
    sessions.fail_save(Some(error));
    let canceled = caller.with_call("call-cancel").cancel(&task).await;
    sessions.fail_save(None);
    assert_eq!(state(&canceled), "TASK_STATE_CANCELED");
    let next = beside(&task, text("again"));
    let next = caller.with_call("call-next").send(next).await;
    assert_eq!(state(&next), "TASK_STATE_COMPLETED");
    assert_eq!(answer(&next), ["next"]);
    let stored = caller.with_call("call-read").get(&task).await;
    assert_eq!(state(&stored), "TASK_STATE_CANCELED");
    assert_eq!(stored.get("artifacts"), None);
    assert!(store.has("get", "call-cancel"));
    assert!(store.has("put", "call-cancel"));
}

#[tokio::test]
async fn test_shared_unversioned_store_only_allows_the_executing_replica_to_cancel() {
    let agent = ScriptedAgent::new(Act::Wait(Vec::new()));
    let store = Arc::new(InMemoryTaskStore::new());
    let new = || Caller::local(host(agent.clone()).task_store(Arc::clone(&store) as _));
    let (owner, other) = (new(), new());
    let task = owner.begin(text("hi")).await;
    agent.until_open(1).await;
    let (_, reason) = other.refused(on(&task, text("continue"))).await;
    assert_eq!(
        reason,
        "This task is still running and cannot be continued."
    );
    let id = json!({"id": task["id"]});
    let (_, reason) = other.error("CancelTask", id.clone()).await;
    assert_eq!(reason, NOT_HERE);
    // Somebody who only watches the task there does not run it.
    let body = crate::support::envelope("SubscribeToTask", &id);
    let watching = {
        let other = other.clone();
        tokio::spawn(async move { other.post(body).await })
    };
    tokio::time::sleep(Duration::from_millis(20)).await;
    let (_, reason) = other.error("CancelTask", id).await;
    assert_eq!(reason, NOT_HERE);
    watching.abort();
    assert_eq!(state(&owner.get(&task).await), "TASK_STATE_WORKING");
    let canceled = owner.cancel(&task).await;
    assert_eq!(state(&canceled), "TASK_STATE_CANCELED");
}

#[tokio::test]
async fn test_shutdown_waits_for_task_persistence_up_to_the_grace_period() {
    for is_released in [true, false] {
        let store = Delayed::new();
        let agent = ScriptedAgent::new(Act::Stream(text_updates("m1", &["done"])));
        let config = HostConfig {
            shutdown_timeout: Duration::from_millis(500),
            ..local()
        };
        let host = host(agent).task_store(Arc::new(store.clone()));
        let site = Site::start(host, config).await;
        let started = site.result("SendMessage", &at_once(&text("hi"))).await;
        let id = json!({"id": started["task"]["id"]});
        in_time(store.saving.acquire()).await.unwrap().forget();
        let before = site.result("GetTask", &id).await;
        assert_eq!(state(&before), "TASK_STATE_WORKING");
        site.end();
        tokio::time::sleep(Duration::from_millis(50)).await;
        assert!(!site.serving.is_finished());
        if is_released {
            store.release.add_permits(1);
        }
        in_time(site.serving).await.unwrap().unwrap();
        let stored = agent_framework_a2a::server::TaskStore::list(
            store.store.as_ref(),
            &serde_json::from_value(json!({})).unwrap(),
        );
        let stored = serde_json::to_value(stored.await.unwrap()).unwrap();
        let expected = if is_released {
            "TASK_STATE_COMPLETED"
        } else {
            "TASK_STATE_WORKING"
        };
        assert_eq!(state(&stored["tasks"][0]), expected);
        store.release.add_permits(1);
    }
}
