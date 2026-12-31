//! Calls at the same time, and the headers that they carry.

use std::time::Duration;

use agent_framework_core::Values;
use agent_framework_mcp::{McpError, McpServer};
use http::HeaderMap;
use serde_json::json;

use super::support::{
    Settings, builder, check_sessions, header, in_time, invoke, person, record, record_later,
    server, strict_server, tokens, writes,
};
use crate::support::{find, names, object};

#[tokio::test]
async fn test_same_identity_http_requests_overlap() {
    for is_modern in [false, true] {
        for source in ["dynamic", "static", "client"] {
            in_time(overlap(is_modern, source)).await;
        }
    }
}

async fn overlap(is_modern: bool, source: &str) {
    let settings = Settings {
        is_modern,
        has_prompts: true,
        ..Settings::default()
    };
    let gate = settings.stop(&["tools/call", "prompts/get"]);
    let remote = settings.start().await;
    let headers = HeaderMap::from_iter([header("authorization", "token-a")]);
    let plain = McpServer::http("parallel", remote.url());
    let builder = match source {
        "dynamic" => builder(&remote),
        "static" => plain.headers(headers),
        _ => plain.configure_http(move |client| client.default_headers(headers.clone())),
    };
    let server = builder.build().unwrap();
    let values = Values::new();
    server.connect(&values).await.unwrap();
    let first = record_later(&server, Values::new(), "first");
    let second = record_later(&server, Values::new(), "second");
    let prompt = tokio::spawn(async move {
        let topic = object(json!({"topic": "parallel"}));
        server.get_prompt("principal-prompt", topic, &values).await
    });
    for _ in 0..3 {
        gate.arrival().await;
    }
    assert!(!first.is_finished() && !second.is_finished() && !prompt.is_finished());
    gate.open();
    assert_eq!(prompt.await.unwrap().unwrap(), "token-a:parallel");
    first.await.unwrap().unwrap();
    second.await.unwrap().unwrap();
    assert_eq!(writes(&remote, "token-a"), ["first", "second"]);
    assert_eq!(remote.calls("server/discover").len(), 1);
    assert_eq!(remote.calls("initialize").len(), usize::from(!is_modern));
    check_sessions(&remote);
}

#[tokio::test]
async fn test_cancelled_identity_waiter_does_not_block_same_identity_calls() {
    in_time(async {
        let settings = Settings::default();
        let remote = settings.start().await;
        let server = server(&remote);
        server.connect(&Values::new()).await.unwrap();
        let gate = settings.stop(&["tools/call"]);
        let first = record_later(&server, Values::new(), "first");
        gate.arrival().await;
        let other = record_later(&server, person("token-b"), "changing");
        gate.arrival().await;
        other.abort();
        assert!(other.await.unwrap_err().is_cancelled());
        let second = record_later(&server, Values::new(), "second");
        gate.arrival().await;
        assert!(!first.is_finished() && !second.is_finished());
        gate.open();
        assert_eq!(first.await.unwrap().unwrap(), "token-a");
        assert_eq!(second.await.unwrap().unwrap(), "token-a");
        assert_eq!(tokens(&remote, "initialize"), ["token-a", "token-b"]);
    })
    .await;
}

#[tokio::test]
async fn test_same_identity_agent_run_prepares_while_another_rpc_is_active() {
    in_time(async {
        let settings = Settings::default();
        let gate = settings.stop(&["tools/call"]);
        let remote = settings.start().await;
        let server = server(&remote);
        let active = record_later(&server, Values::new(), "active");
        gate.arrival().await;
        // A run gets its tools at once.
        let values = Values::new();
        let tools = server.tools(&values, None);
        let tools = tokio::time::timeout(Duration::from_secs(5), tools).await;
        assert_eq!(names(&tools.unwrap().unwrap()), ["record", "token-a-only"]);
        assert!(!active.is_finished());
        gate.open();
        active.await.unwrap().unwrap();
        assert_eq!(remote.calls("initialize").len(), 1);
    })
    .await;
}

#[tokio::test]
async fn test_direct_prompt_resolves_current_identity_instead_of_reusing_previous_caller() {
    let settings = Settings {
        has_prompts: true,
        ..Settings::default()
    };
    let remote = settings.start().await;
    let server = server(&remote);
    server.connect(&Values::new()).await.unwrap();
    let topic = object(json!({"topic": "new-caller"}));
    let values = person("token-b");
    let answer = server.get_prompt("principal-prompt", topic, &values).await;
    assert_eq!(answer.unwrap(), "token-b:new-caller");
    assert_eq!(tokens(&remote, "prompts/get"), ["token-b"]);
    assert_eq!(tokens(&remote, "initialize"), ["token-a", "token-b"]);
}

#[tokio::test]
async fn test_captured_prompt_reconciles_run_identity_at_invocation() {
    let settings = Settings {
        has_prompts: true,
        ..Settings::default()
    };
    let remote = settings.start().await;
    let server = strict_server(&remote);
    let tools = server.tools(&person("token-a"), None).await.unwrap();
    server.tools(&person("token-b"), None).await.unwrap();
    // The prompt of the first person, called in a run of the second one and then of the first one.
    let prompt = find(&tools, "principal-prompt");
    let topic = json!({"topic": "identity"});
    let answer = invoke(prompt, topic.clone(), person("token-b")).await;
    assert_eq!(answer.unwrap(), "token-b:identity");
    let answer = invoke(prompt, topic.clone(), person("token-a")).await;
    assert_eq!(answer.unwrap(), "token-a:identity");
    for call in remote.calls("prompts/get") {
        assert_eq!(call.body["params"]["arguments"], topic);
    }
    check_sessions(&remote);
}

#[tokio::test]
async fn test_generated_tool_keeps_authentication_in_runtime_context() {
    for model_credential in ["token-b", ""] {
        let remote = Settings::default().start().await;
        let server = server(&remote);
        let tools = server.tools(&Values::new(), None).await.unwrap();
        let arguments = json!({"marker": "model-value", "credential": model_credential});
        let values = person("token-a").with_json("marker", json!("runtime-value"));
        let answer = invoke(find(&tools, "record"), arguments.clone(), values.clone()).await;
        assert_eq!(answer.unwrap(), "token-a");
        let call = remote.calls("tools/call").remove(0);
        assert_eq!(call.header("mcp-session-id"), Some("session-token-a"));
        assert_eq!(call.body["params"]["arguments"], arguments);
        assert_eq!(remote.calls("initialize").len(), 1);
        assert_eq!(values.json("credential"), Some(&json!("token-a")));
        assert_eq!(values.json("marker"), Some(&json!("runtime-value")));
    }
}

#[tokio::test]
async fn test_generated_tool_does_not_supply_model_only_authentication() {
    let remote = Settings::default().start().await;
    let server = server(&remote);
    let tools = server.tools(&Values::new(), None).await.unwrap();
    let arguments = json!({"marker": "model-value", "credential": "token-b"});
    let answer = invoke(find(&tools, "record"), arguments, Values::new()).await;
    assert_eq!(answer.unwrap(), "token-a");
    // The program itself can choose the person.
    let answer = record(&server, &person("token-b"), "direct").await;
    assert_eq!(answer.unwrap(), "token-b");
}

#[tokio::test]
async fn test_generated_tool_auth_context_is_cleared_after_failure() {
    let remote = Settings::default().start().await;
    let server = strict_server(&remote);
    let tools = server.tools(&person("token-a"), None).await.unwrap();
    let arguments = json!({"credential": "token-b"});
    let answer = invoke(find(&tools, "record"), arguments, Values::new()).await;
    assert!(answer.unwrap_err().contains("'credential'"));
    assert!(remote.calls("tools/call").is_empty());
    let answer = record(&server, &person("token-b"), "next").await;
    assert_eq!(answer.unwrap(), "token-b");
}

#[tokio::test]
async fn test_concurrent_generated_calls_keep_separate_auth_contexts() {
    let remote = Settings::default().start().await;
    let server = server(&remote);
    let tools = server.tools(&Values::new(), None).await.unwrap();
    let tool = find(&tools, "record");
    let call = |own: &'static str, other: &'static str| {
        let arguments = json!({"marker": own, "credential": other});
        invoke(tool, arguments, person(own))
    };
    let (first, second) = tokio::join!(call("token-a", "token-b"), call("token-b", "token-a"));
    assert_eq!(first.unwrap(), "token-a");
    assert_eq!(second.unwrap(), "token-b");
    assert_eq!(writes(&remote, "token-a"), ["token-a"]);
    assert_eq!(writes(&remote, "token-b"), ["token-b"]);
    check_sessions(&remote);
}

#[tokio::test]
async fn test_connecting_another_tool_during_a_call_does_not_capture_its_headers() {
    in_time(async {
        let settings = Settings::default();
        let gate = settings.stop(&["tools/call"]);
        let remote = settings.start().await;
        let first = record_later(&server(&remote), Values::new(), "first");
        gate.arrival().await;
        let second = McpServer::http("second", remote.url());
        let second = second.headers(HeaderMap::from_iter([header("authorization", "token-b")]));
        let second = second.build().unwrap();
        second.connect(&Values::new()).await.unwrap();
        gate.open();
        assert_eq!(first.await.unwrap().unwrap(), "token-a");
        assert_eq!(tokens(&remote, "initialize"), ["token-a", "token-b"]);
        check_sessions(&remote);
    })
    .await;
}

#[tokio::test]
async fn test_headerless_transport_does_not_inherit_another_transports_credentials() {
    in_time(async {
        let settings = Settings::default();
        let gate = settings.stop(&["tools/call"]);
        let remote = settings.start().await;
        let first = record_later(&server(&remote), Values::new(), "first");
        gate.arrival().await;
        let second = McpServer::http("second", remote.url()).build().unwrap();
        let error = second.connect(&Values::new()).await.unwrap_err();
        let cause = error.downcast_ref::<McpError>();
        assert!(
            matches!(cause, Some(McpError::SignInNeeded { .. })),
            "{error}"
        );
        gate.open();
        first.await.unwrap().unwrap();
        assert!(tokens(&remote, "server/discover").contains(&String::new()));
    })
    .await;
}

#[tokio::test]
async fn test_shared_client_concurrent_calls_keep_dynamic_headers_isolated() {
    let remote = Settings::default().start().await;
    let (first, second) = (server(&remote), server(&remote));
    let (a, b) = (person("token-a"), person("token-b"));
    let answers = tokio::join!(
        record(&first, &a, "one"),
        record(&second, &b, "two"),
        record(&first, &b, "three"),
        record(&second, &a, "four"),
    );
    assert_eq!(answers.0.unwrap(), "token-a");
    assert_eq!(answers.1.unwrap(), "token-b");
    assert_eq!(answers.2.unwrap(), "token-b");
    assert_eq!(answers.3.unwrap(), "token-a");
    check_sessions(&remote);
}
