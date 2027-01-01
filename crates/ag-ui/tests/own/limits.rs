//! One person cannot use up what all people share.

use agent_framework_ag_ui::{
    Endpoint, EndpointBuilder, MemorySnapshots, SnapshotStore as _, ThreadKey,
};
use agent_framework_core::types::ErrorKind;
use agent_framework_testkit::in_time;
use http::StatusCode;

use crate::support::*;

/// An endpoint for runs that never end. The state of a request says who asks.
fn endless(change: impl FnOnce(EndpointBuilder) -> EndpointBuilder) -> Endpoint {
    let endpoint = open_to_state(Playing::new(|_, _| std::future::pending()));
    change(endpoint.keepalive(None).detached()).build().unwrap()
}

/// Starts a run and goes away. A run without a thread counts too.
async fn start(endpoint: &Endpoint, scope: &str, thread: Option<&str>) -> StatusCode {
    let mut input = user("Hello");
    input["state"] = json!({"scope": scope});
    if let Some(thread) = thread {
        input["thread_id"] = json!(thread);
    }
    in_time(endpoint.handle(request(input.to_string())))
        .await
        .status()
}

#[tokio::test]
async fn one_person_cannot_take_all_detached_runs() {
    let endpoint = endless(|it| it.max_detached(8));
    for thread in [Some("1"), None] {
        assert_eq!(start(&endpoint, "ana", thread).await, StatusCode::OK);
    }
    for thread in [Some("3"), None] {
        let status = start(&endpoint, "ana", thread).await;
        assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    }
    assert_eq!(start(&endpoint, "ben", Some("1")).await, StatusCode::OK);
}

/// A quarter of a small number is less than one.
#[tokio::test]
async fn each_scope_can_have_at_least_one_detached_run() {
    let endpoint = endless(|it| it.max_detached(2));
    assert_eq!(start(&endpoint, "ana", Some("1")).await, StatusCode::OK);
    let status = start(&endpoint, "ana", Some("2")).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);
    assert_eq!(start(&endpoint, "ben", Some("1")).await, StatusCode::OK);
    let status = start(&endpoint, "eva", Some("1")).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
}

#[tokio::test]
async fn the_program_chooses_how_many_detached_runs_a_scope_has() {
    let endpoint = endless(|it| it.max_detached(4).max_detached_per_scope(3));
    for thread in ["1", "2", "3"] {
        assert_eq!(start(&endpoint, "ana", Some(thread)).await, StatusCode::OK);
    }
    let status = start(&endpoint, "ana", Some("4")).await;
    assert_eq!(status, StatusCode::TOO_MANY_REQUESTS);

    let none = open_to(Playing::new(|_, _| std::future::pending()), SCOPE);
    let error = none.max_detached_per_scope(0).build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
}

/// There is nobody who could lose a place.
#[tokio::test]
async fn a_single_user_can_take_all_detached_runs() {
    let source = Playing::new(|_, _| std::future::pending());
    let endpoint = Endpoint::builder(source).single_user().keepalive(None);
    let endpoint = endpoint.detached().max_detached(4).build().unwrap();
    for thread in ["1", "2", "3", "4"] {
        let status = start(&endpoint, "", Some(thread)).await;
        assert_eq!(status, StatusCode::OK);
    }
    let status = start(&endpoint, "", Some("5")).await;
    assert_eq!(status, StatusCode::SERVICE_UNAVAILABLE);
}

/// A run that ends gives the place of its scope back.
#[tokio::test]
async fn the_place_of_a_scope_is_free_again_after_the_run() {
    let source = Playing::new(|_, _| async { Ok(()) });
    let endpoint = open_to_state(source).keepalive(None).detached();
    let endpoint = endpoint.max_detached(1).build().unwrap();
    for thread in [Some("1"), Some("1"), None, None] {
        let mut input = user("Hello");
        input["state"] = json!({"scope": "ana"});
        if let Some(thread) = thread {
            input["thread_id"] = json!(thread);
        }
        assert_eq!(send(&endpoint, &input).await.status, StatusCode::OK);
    }
}

#[tokio::test]
async fn many_threads_of_one_person_keep_the_one_of_another() {
    let store = MemorySnapshots::with_max(3).unwrap();
    let note = json!({"messages": [{"id": "m1"}]});
    keep(&store, "ben", "thread", &note).await;
    for thread in ["1", "2", "3", "4"] {
        keep(&store, "ana", thread, &note).await;
    }
    assert!(!kept(&store, "ben", "thread").await.is_null());
    for (thread, is_kept) in [("1", false), ("2", false), ("3", true), ("4", true)] {
        let found = kept(&store, "ana", thread).await;
        assert_eq!(!found.is_null(), is_kept, "{thread}");
    }
}

/// When all people have the same number of threads, the oldest one goes.
#[tokio::test]
async fn a_full_store_takes_a_new_person() {
    let store = MemorySnapshots::with_max(2).unwrap();
    let note = json!({"messages": []});
    for person in ["ana", "ben", "ana", "eva"] {
        keep(&store, person, "thread", &note).await;
    }
    assert!(!kept(&store, "ana", "thread").await.is_null());
    assert!(kept(&store, "ben", "thread").await.is_null());
    assert!(!kept(&store, "eva", "thread").await.is_null());
}

#[tokio::test]
async fn the_snapshots_have_a_limit_in_bytes() {
    let store = MemorySnapshots::new().total_bytes(100_000);
    let note = |length: usize| json!({"messages": [{"content": "x".repeat(length)}]});
    keep(&store, "ben", "thread", &note(10)).await;
    for thread in ["1", "2", "3"] {
        keep(&store, "ana", thread, &note(40_000)).await;
    }
    assert!(!kept(&store, "ben", "thread").await.is_null());
    for (thread, is_kept) in [("1", false), ("2", true), ("3", true)] {
        let found = kept(&store, "ana", thread).await;
        assert_eq!(!found.is_null(), is_kept, "{thread}");
    }

    // One that is too large alone is an error. It pushes nobody out, and the last one stays.
    let large = serde_json::from_value(note(200_000)).unwrap();
    let key = ThreadKey::new("ben", "thread").unwrap();
    let error = store.save(&key, large).await.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Storage);
    assert!(!kept(&store, "ben", "thread").await.is_null());
    assert!(!kept(&store, "ana", "3").await.is_null());
}
