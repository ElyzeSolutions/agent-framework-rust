//! Values that a caller sends for the agent.

use agent_framework_core::Values;
use agent_framework_core::types::JsonMap;

use super::*;
use crate::remote::metadata;

/// The JSON values of the run after a request with this metadata.
async fn values(agent: &FakeAgent, executor: &A2AExecutor, sent: Value) -> JsonMap {
    let context = ExecutorContext {
        metadata: metadata(sent),
        ..context("Hello")
    };
    events(executor, context).await;
    agent.requests()[0].values.all_json().clone()
}

/// What a client of the framework sends.
fn forwarded(tools: &Value, client: &Value) -> Value {
    json!({"agent_framework": {"function_invocation_kwargs": tools, "client_kwargs": client}})
}

fn map(value: Value) -> JsonMap {
    serde_json::from_value(value).unwrap()
}

async fn accepted(tools: &[&str], client: &[&str], sent: Value) -> JsonMap {
    let agent = FakeAgent::saying("Hi");
    let executor = A2AExecutor::builder(agent.clone())
        .accept_tool_values(tools.iter().copied())
        .accept_client_values(client.iter().copied())
        .build()
        .unwrap();
    values(&agent, &executor, sent).await
}

/// A run has one list of values in Rust.
#[tokio::test]
async fn test_accepted_keys_are_passed_to_agent_run() {
    let tools = json!({"tenant": "acme", "other": 1});
    let client = json!({"trace": {"id": "abc"}, "other": 2});
    let values = accepted(&["tenant"], &["trace"], forwarded(&tools, &client)).await;
    assert_eq!(
        values,
        map(json!({"tenant": "acme", "trace": {"id": "abc"}}))
    );
}

#[tokio::test]
async fn test_each_destination_is_authorized_independently() {
    let sent = forwarded(&json!({}), &json!({"tenant": "injected"}));
    assert_eq!(accepted(&["tenant"], &[], sent).await.len(), 0);
    let sent = forwarded(&json!({"tenant": "acme"}), &json!({"tenant": "injected"}));
    let values = accepted(&["tenant"], &[], sent).await;
    assert_eq!(values, map(json!({"tenant": "acme"})));
}

#[tokio::test]
async fn test_client_kwargs_require_their_own_opt_in() {
    let sent = forwarded(&json!({"trace": "tool"}), &json!({"trace": "abc"}));
    let values = accepted(&[], &["trace"], sent).await;
    assert_eq!(values, map(json!({"trace": "abc"})));
}

#[tokio::test]
async fn test_nothing_is_accepted_by_default() {
    let sent = forwarded(&json!({"tenant": "acme"}), &json!({"trace": "abc"}));
    assert_eq!(accepted(&[], &[], sent).await.len(), 0);
}

#[tokio::test]
async fn test_configured_run_kwargs_win_on_conflict() {
    let agent = FakeAgent::saying("Hi");
    let own = Values::new()
        .with_json("tenant", "server")
        .with_json("fixed", true);
    let builder = A2AExecutor::builder(agent.clone()).values(own);
    let executor = builder
        .accept_tool_values(["tenant", "extra"])
        .build()
        .unwrap();
    let sent = forwarded(&json!({"tenant": "caller", "extra": "x"}), &json!({}));
    let values = values(&agent, &executor, sent).await;
    assert_eq!(
        values,
        map(json!({"tenant": "server", "fixed": true, "extra": "x"}))
    );
}

#[test]
fn test_framework_owned_names_cannot_be_accepted() {
    for reserved in [
        "stream",
        "messages",
        "options",
        "session",
        "middleware",
        "client_kwargs",
        "_internal",
    ] {
        let builder = || A2AExecutor::builder(FakeAgent::saying("Hi"));
        let names = ["tenant", reserved];
        let results = [
            builder().accept_tool_values(names).build(),
            builder().accept_client_values(names).build(),
        ];
        for result in results {
            let error = result.err().unwrap();
            let text = format!("cannot contain framework-owned names: {reserved}.");
            assert!(error.message().ends_with(&text), "{error}");
        }
    }
}

#[tokio::test]
async fn test_malformed_metadata_is_ignored() {
    for sent in [
        json!({}),
        json!({"agent_framework": "text"}),
        json!({"agent_framework": {"client_kwargs": "text"}}),
    ] {
        assert_eq!(accepted(&["tenant"], &["tenant"], sent).await.len(), 0);
    }
}

#[tokio::test]
async fn test_accepted_function_invocation_kwargs_are_passed_when_streaming() {
    let agent = FakeAgent::saying("Hi");
    let builder = A2AExecutor::builder(agent.clone()).stream(true);
    let executor = builder.accept_tool_values(["tenant"]).build().unwrap();
    let sent = forwarded(&json!({"tenant": "acme"}), &json!({}));
    let values = values(&agent, &executor, sent).await;
    assert_eq!(values, map(json!({"tenant": "acme"})));
}
