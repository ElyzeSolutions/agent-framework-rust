//! A process that the service starts again from a kept memory.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

use agent_framework_core::types::{Error, ErrorKind};
use agent_framework_foundry_hosting::{FoundryServer, HostConfig, LiveConfig};
use axum::Router;
use http::StatusCode;
use serde_json::{Value, json};

use crate::server::{post, read};

fn hosted(session_id: &str) -> LiveConfig {
    let config = HostConfig {
        is_hosted: true,
        session_id: session_id.to_owned(),
        ..HostConfig::default()
    };
    config.into()
}

fn context(session: &str, restore: &str, variables: &Value) -> Value {
    json!({"session_context": {
        "session_id": session,
        "restore_id": restore,
        "session_env_overrides": variables,
    }})
}

async fn after(router: &Router, body: &Value) -> (StatusCode, Value) {
    read(post(router, "/_agent/after-restore", body).await).await
}

#[tokio::test]
async fn a_restore_gives_new_settings_one_time() {
    let live = hosted("template");
    let calls = Arc::new(AtomicUsize::new(0));
    let (seen, counter) = (live.clone(), Arc::clone(&calls));
    let server = FoundryServer::new(live.clone()).after_restore(move |session| {
        counter.fetch_add(1, Ordering::SeqCst);
        assert_eq!(seen.now().session_id, session.session_id);
        async { Ok(()) }
    });
    let router = server.into_router();
    let body = context("s-1", "r-1", &json!({"SECRET": "blue", "PORT": "9999"}));
    let ok = (StatusCode::OK, json!({"status": "ok"}));
    assert_eq!(after(&router, &body).await, ok);
    assert_eq!(live.now().session_id, "s-1");
    assert_eq!(live.variable("SECRET").as_deref(), Some("blue"));
    assert_eq!(after(&router, &body).await, ok);
    assert_eq!(calls.load(Ordering::SeqCst), 1);

    let other = context("s-2", "r-2", &json!({}));
    let (status, body) = after(&router, &other).await;
    assert_eq!(status, StatusCode::CONFLICT);
    assert_eq!(body["error"]["code"], "session_mismatch");
    assert_eq!(live.now().session_id, "s-1");
}

#[tokio::test]
async fn a_failed_restore_takes_the_settings_back() {
    let live = hosted("template");
    let results = Arc::new(Mutex::new(vec![Ok(()), Err("private reason")]));
    let server = FoundryServer::new(live.clone()).after_restore(move |_| {
        let result = results.lock().unwrap().pop().unwrap();
        async move { result.map_err(|text: &str| Error::new(ErrorKind::Agent, text)) }
    });
    let router = server.into_router();
    let body = context("s-1", "r-1", &json!({"SECRET": "blue"}));
    let (status, answer) = after(&router, &body).await;
    assert_eq!(status, StatusCode::INTERNAL_SERVER_ERROR);
    assert_eq!(answer["error"]["code"], "after_restore_failed");
    assert!(!answer.to_string().contains("private"));
    assert_eq!(live.now().session_id, "template");
    assert_eq!(live.variable("SECRET"), None);
    assert_eq!(after(&router, &body).await.0, StatusCode::OK);
    assert_eq!(live.now().session_id, "s-1");
}

#[tokio::test]
async fn wrong_requests_change_nothing() {
    let live = hosted("template");
    let router = FoundryServer::new(live.clone()).into_router();
    for body in [
        json!([]),
        json!({}),
        context("", "r", &json!({})),
        context("s", "", &json!({})),
        context("s", "r", &json!({"A=B": "x"})),
        context("s", "r", &json!({"A": 1})),
        context("s", "r", &json!({"FOUNDRY_AGENT_SESSION_ID": "other"})),
        context("s", "r", &json!({"FOUNDRY_AGENT_SESSION_GUID": "no guid"})),
    ] {
        let (status, answer) = after(&router, &body).await;
        assert_eq!(status, StatusCode::BAD_REQUEST);
        let code = "invalid_after_restore_request";
        assert_eq!(answer["error"]["code"], code);
    }
    assert_eq!(live.now().session_id, "template");
}

#[tokio::test]
async fn the_function_before_a_snapshot_runs_one_time_for_each_start() {
    let calls = Arc::new(AtomicUsize::new(0));
    let counter = Arc::clone(&calls);
    let server = FoundryServer::new(hosted("template")).before_snapshot(move || {
        counter.fetch_add(1, Ordering::SeqCst);
        async { Ok(()) }
    });
    let router = server.into_router();
    for path in ["/_agent/before-snapshot", "/_before_snapshot"] {
        let answer = post(&router, path, &json!({})).await;
        assert_eq!(answer.status(), StatusCode::OK);
    }
    assert_eq!(calls.load(Ordering::SeqCst), 1);
    after(&router, &context("s", "r", &json!({}))).await;
    post(&router, "/_agent/before-snapshot", &json!({})).await;
    assert_eq!(calls.load(Ordering::SeqCst), 2);
}

/// On your own machine another program could change the settings with these routes.
#[tokio::test]
async fn an_own_machine_has_no_such_routes() {
    let router = FoundryServer::from(HostConfig::default()).into_router();
    let body = context("s", "r", &json!({}));
    let answer = post(&router, "/_agent/after-restore", &body).await;
    assert_eq!(answer.status(), StatusCode::NOT_FOUND);
}
