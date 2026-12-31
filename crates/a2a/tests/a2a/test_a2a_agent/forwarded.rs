//! Values of the program for the other agent.

use agent_framework_a2a::A2AAgent;
use agent_framework_core::types::ErrorKind;
use agent_framework_core::{RunRequest, Values};
use serde_json::{Value, json};

use crate::remote::*;

/// An agent that sends the values with these names.
async fn agent(remote: &Remote, names: &[&str]) -> A2AAgent {
    let names = || names.iter().copied();
    let builder = remote.builder().forward_tool_values(names());
    let agent = builder.forward_client_values(names()).build().await;
    remote.add(says("msg-1", "Done"));
    agent.unwrap()
}

fn hello(values: Values) -> RunRequest {
    RunRequest {
        values,
        ..RunRequest::new("Hello")
    }
}

/// A run has one list of values. The agent decides to which group a value belongs.
#[tokio::test]
async fn test_run_forwards_selected_kwargs_in_request_metadata() {
    let remote = Remote::default();
    let builder = remote.builder().forward_tool_values(["tenant"]);
    let agent = builder
        .forward_client_values(["trace"])
        .build()
        .await
        .unwrap();
    remote.add(says("msg-1", "Done"));
    let values = Values::new()
        .with_json("tenant", "acme")
        .with_json("secret", "do-not-send")
        .with_json("trace", json!({"id": "abc"}))
        .with_json("other", 1);
    whole(&agent, hello(values)).await;
    let request = remote.request();
    let expected = json!({"agent_framework": {
        "function_invocation_kwargs": {"tenant": "acme"},
        "client_kwargs": {"trace": {"id": "abc"}},
    }});
    assert_eq!(request.metadata, metadata(expected));
    assert_eq!(request.message.metadata, None);
}

#[tokio::test]
async fn test_run_forwards_nothing_by_default() {
    let remote = Remote::default();
    let agent = agent(&remote, &[]).await;
    let values = Values::new()
        .with_json("tenant", "acme")
        .with_json("trace", "abc");
    whole(&agent, hello(values)).await;
    assert_eq!(remote.request().metadata, None);
}

#[tokio::test]
async fn test_run_forwards_nothing_when_selected_keys_absent() {
    let remote = Remote::default();
    let agent = agent(&remote, &["tenant"]).await;
    whole(&agent, hello(Values::new().with_json("trace", "abc"))).await;
    assert_eq!(remote.request().metadata, None);
}

/// NaN, infinite numbers and broken texts cannot be in a JSON value of Rust.
#[tokio::test]
async fn test_run_rejects_values_protobuf_struct_cannot_carry() {
    let too_large = json!(9_007_199_254_740_993_u64);
    let too_small = json!(-9_007_199_254_740_993_i64);
    let nested = json!({"list": [1, {"deep": u64::MAX}]});
    for value in [too_large, too_small, nested] {
        let remote = Remote::default();
        let agent = agent(&remote, &["tenant"]).await;
        let request = hello(Values::new().with_json("tenant", value));
        let error = try_whole(&agent, request).await.unwrap_err();
        assert_eq!(error.kind(), ErrorKind::AgentInvalidRequest);
        assert_eq!(remote.calls().len(), 0);
    }
}

#[tokio::test]
async fn test_run_forwards_integers_at_the_exact_boundary() {
    let remote = Remote::default();
    let agent = agent(&remote, &["count"]).await;
    let count = 9_007_199_254_740_992_u64;
    whole(&agent, hello(Values::new().with_json("count", count))).await;
    let sent = serde_json::to_value(remote.request().metadata).unwrap();
    let sent: &Value = &sent["agent_framework"]["client_kwargs"]["count"];
    assert_eq!(sent.as_u64(), Some(count));
}
