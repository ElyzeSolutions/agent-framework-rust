//! `AzureBlobAgentSessionStoreTests.cs`

use std::collections::BTreeSet;
use std::sync::Arc;

use agent_framework_agent::SessionStore;
use agent_framework_core::{AgentStream, RunRequest, StopToken};
use agent_framework_hosting::{AgentState, Owner};
use agent_framework_testkit::{Logs, ScriptedAgent};
use agent_framework_transport::ServiceError;
use serde_json::Value;

use crate::support::{Service, key, session, text, write};

const AGENT: (&str, &str) = ("agent", "assistant");

#[tokio::test]
async fn save_and_get_session_async_persists_across_store_and_agent_instances_async() {
    let service = Service::new();
    let key = key("session-1", &[AGENT]);
    service.store().save(&key, &session("kept")).await.unwrap();
    let loaded = service.store().load(&key).await.unwrap().unwrap();
    assert_eq!(text(&loaded), "kept");
}

#[tokio::test]
async fn save_and_get_session_async_supports_distinct_long_opaque_ids_async() {
    let service = Service::new();
    let store = service.store();
    let id = "a/é ?#".repeat(1000);
    let (first, second) = (format!("{id}1"), format!("{id}2"));
    for id in [&first, &second] {
        let key = key(id, &[AGENT]);
        store.save(&key, &session(id)).await.unwrap();
    }
    for id in [&first, &second] {
        let loaded = store.load(&key(id, &[AGENT])).await.unwrap();
        assert_eq!(text(&loaded.unwrap()), *id);
    }
    assert!(service.names().iter().all(|name| name.len() == 137));
}

#[tokio::test]
async fn get_session_async_missing_session_returns_null_async() {
    let service = Service::new();
    let store = service.store();
    let missing = key("missing", &[AGENT]);
    // First without a container, then without the blob.
    assert!(store.load(&missing).await.unwrap().is_none());
    let other = key("other", &[AGENT]);
    store.save(&other, &session("one")).await.unwrap();
    assert!(store.load(&missing).await.unwrap().is_none());
}

#[tokio::test]
async fn save_and_get_session_async_isolates_partitions_async() {
    let store = Service::new().store();
    let of = |user| key("session-1", &[AGENT, ("user", user)]);
    store.save(&of("a"), &session("of a")).await.unwrap();
    assert!(store.load(&of("b")).await.unwrap().is_none());
    store.save(&of("b"), &session("of b")).await.unwrap();
    store.delete(&of("b")).await.unwrap();
    let kept = store.load(&of("a")).await.unwrap().unwrap();
    assert_eq!(text(&kept), "of a");
}

#[tokio::test]
async fn save_and_get_session_async_scoped_and_unscoped_identifiers_do_not_collide_async() {
    let service = Service::new();
    let store = service.store();
    // Each text tries to look like the parts of another key.
    let keys = [
        key("session-1", &[AGENT, ("user", "u")]),
        key("session-1", &[AGENT]),
        key("session-1|n4:user|v1:u|", &[AGENT]),
        key("s9:session-1|n4:user|v1:u|", &[AGENT]),
        key("session-1", &[AGENT, ("user", "u|n1:x|v1:y")]),
        key("session-1", &[AGENT, ("user", "u"), ("x", "y")]),
    ];
    for (number, key) in keys.iter().enumerate() {
        let session = session(&number.to_string());
        store.save(key, &session).await.unwrap();
    }
    for (number, key) in keys.iter().enumerate() {
        let loaded = store.load(key).await.unwrap().unwrap();
        assert_eq!(text(&loaded), number.to_string());
    }
    let names: BTreeSet<_> = service.names().into_iter().collect();
    assert_eq!(names.len(), keys.len());
}

#[tokio::test]
async fn save_and_get_session_async_isolates_agent_ids_async() {
    let store = Service::new().store();
    let of = |agent| key("session-1", &[("agent", agent)]);
    store.save(&of("one"), &session("of one")).await.unwrap();
    assert!(store.load(&of("two")).await.unwrap().is_none());
}

/// The name that .NET gives to the same key.
#[tokio::test]
async fn save_session_async_agent_id_partition_uses_same_blob_path_as_agent_namespace_async() {
    let service = Service::new();
    let key = key("session-1", &[AGENT, ("user", "user-1")]);
    service.store().save(&key, &session("one")).await.unwrap();
    // SHA-256 of "assistant" and of "s9:session-1|n4:user|v6:user-1|".
    let agent = "A39A7FFAD4A3013F29DA97B84F264337F234C1CF9B3C40C7C30C677A8A18609A";
    let session = "DCF289AFCE97F89F06A93C276C80A5804C6DF1ABE744C080E14B860055C2DA9C";
    assert_eq!(service.names(), [format!("v2/{agent}/{session}.json")]);
}

#[tokio::test]
async fn save_session_async_overwrites_existing_session_as_json_async() {
    let service = Service::new();
    let store = service.store();
    let key = key("session-1", &[AGENT]);
    let session = session("first");
    store.save(&key, &session).await.unwrap();
    write(&session, "second");
    store.save(&key, &session).await.unwrap();

    let state = service.state();
    let blobs = state.containers.get("sessions").unwrap();
    let [blob] = blobs.values().collect::<Vec<_>>()[..] else {
        panic!("there is one blob");
    };
    let json: Value = serde_json::from_str(&blob.body).unwrap();
    assert_eq!(json["state"]["text"], "second");
    assert_eq!(blob.content_type, "application/json");
}

#[tokio::test]
async fn delete_session_async_removes_stored_session_and_ignores_missing_session_async() {
    let service = Service::new();
    let store = service.store();
    let key = key("session-1", &[AGENT]);
    store.save(&key, &session("one")).await.unwrap();
    store.delete(&key).await.unwrap();
    assert!(store.load(&key).await.unwrap().is_none());
    store.delete(&key).await.unwrap();
    let sent = service.transport.sent();
    let delete = sent.iter().find(|one| one.method == "DELETE").unwrap();
    assert_eq!(delete.headers["x-ms-delete-snapshots"], "include");
}

#[tokio::test]
async fn delete_session_async_missing_container_does_not_throw_and_logs_at_debug_async() {
    let logs = Logs::start();
    let store = Service::new().store();
    let key = key("private-id", &[AGENT]);
    store.delete(&key).await.unwrap();
    let lines = logs.lines();
    assert_eq!(lines.len(), 1);
    assert_eq!(lines[0].0.as_str(), "DEBUG");
    assert!(!lines[0].1.contains("private-id"));
}

#[tokio::test]
async fn delete_session_async_stored_session_does_not_log_async() {
    let store = Service::new().store();
    let key = key("session-1", &[AGENT]);
    store.save(&key, &session("one")).await.unwrap();
    let logs = Logs::start();
    store.delete(&key).await.unwrap();
    assert_eq!(logs.texts(), Vec::<String>::new());
}

#[tokio::test]
async fn get_session_async_missing_container_without_auto_create_propagates_error_async() {
    let service = Service::new();
    let store = service.store().create_container(false);
    let key = key("session-1", &[AGENT]);
    let of_load = store.load(&key).await.unwrap_err();
    let of_save = store.save(&key, &session("one")).await.unwrap_err();
    for error in [of_load, of_save] {
        let cause = std::error::Error::source(&error).unwrap();
        let cause: &ServiceError = cause.downcast_ref().unwrap();
        assert_eq!(cause.code.as_deref(), Some("ContainerNotFound"));
        assert_eq!(cause.status.unwrap(), 404);
    }
    assert!(service.state().containers.is_empty());
}

#[tokio::test]
async fn get_session_async_returns_independent_snapshots_async() {
    let store = Service::new().store();
    let key = key("session-1", &[AGENT]);
    store.save(&key, &session("one")).await.unwrap();
    let first = store.load(&key).await.unwrap().unwrap();
    write(&first, "changed");
    let second = store.load(&key).await.unwrap().unwrap();
    assert_eq!(text(&second), "one");
}

#[tokio::test(flavor = "multi_thread")]
async fn save_session_async_concurrent_first_writes_create_container_safely_async() {
    let service = Service::new();
    let writes: Vec<_> = (0..16)
        .map(|number| {
            // Each write comes from another process.
            let store = service.store();
            tokio::spawn(async move {
                let key = key(&number.to_string(), &[AGENT]);
                store.save(&key, &session("one")).await
            })
        })
        .collect();
    for write in writes {
        write.await.unwrap().unwrap();
    }
    assert_eq!(service.names().len(), 16);
}

#[tokio::test]
async fn hosted_agent_through_test_server_persists_session_in_azurite_async() {
    let service = Service::new();
    for turn in 1..=2_u32 {
        // A new process for each turn.
        let agent = ScriptedAgent::saying("ok").with_info(|info| info.name = Some("bot".into()));
        let state = AgentState::new(agent).sessions(Arc::new(service.store()));
        let key = state.key(&Owner::new("user-1").unwrap(), "chat").unwrap();
        let stop = StopToken::new();
        let opened = state.open(&key, &stop).await.unwrap();
        let count: u32 = opened.session().get("count").unwrap().unwrap_or_default();
        opened.session().set("count", count + 1);
        let agent = state.agent().await.unwrap();
        let request = RunRequest::new("Hello");
        let answer = opened.run(&*agent, request, &stop, AgentStream::finish);
        assert_eq!(answer.await.unwrap().text(), "ok");
        assert_eq!(opened.session().get("count").unwrap(), Some(turn));
    }
    assert_eq!(service.names().len(), 1);
}

#[tokio::test]
async fn constructor_blob_name_prefix_exceeds_azure_limit_throws() {
    let store = Service::new().store();
    assert!(store.clone().name_prefix(&"p".repeat(886)).is_ok());
    let error = store.name_prefix(&"p".repeat(887)).unwrap_err();
    assert!(error.to_string().contains("886"));
}
