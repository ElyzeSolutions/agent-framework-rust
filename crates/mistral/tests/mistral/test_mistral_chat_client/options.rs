use agent_framework_core::types::ErrorKind;
use agent_framework_core::{ChatOptions, Delivery};
use serde_json::{Value, json};

use crate::service::{Server, body, client_of, hello, open, send};

#[test]
fn test_get_response_option_mapping() {
    let options = ChatOptions {
        temperature: Some(0.5),
        max_tokens: Some(100),
        seed: Some(42),
        allow_multiple_tool_calls: Some(false),
        stop: Some(vec!["END".into()]),
        ..open(json!({
            "safe_prompt": true,
            "guardrails": [{"block_on_error": true}],
            "prompt_cache_key": "shared-prefix",
            "reasoning_effort": "high",
            "service_tier": "standard_only",
        }))
    };
    let expected = json!({
        "model": "mistral-small-latest",
        "stream": true,
        "messages": [{"role": "user", "content": "hi"}],
        "temperature": 0.5,
        "max_tokens": 100,
        "random_seed": 42,
        "parallel_tool_calls": false,
        "safe_prompt": true,
        "stop": ["END"],
        "guardrails": [{"block_on_error": true}],
        "prompt_cache_key": "shared-prefix",
        "reasoning_effort": "high",
        "service_tier": "standard_only",
    });
    assert_eq!(body(options).unwrap(), expected);
}

#[test]
fn test_get_response_instructions_prepended_as_system_message() {
    let options = ChatOptions {
        instructions: Some("Be brief.".into()),
        ..ChatOptions::default()
    };
    let body = body(options).unwrap();
    let system = json!({"role": "system", "content": "Be brief."});
    assert_eq!(body["messages"][0], system);
    assert_eq!(body.get("instructions"), None);
}

#[test]
fn test_get_response_model_override() {
    let options = ChatOptions {
        model: Some("mistral-large-latest".into()),
        ..ChatOptions::default()
    };
    assert_eq!(body(options).unwrap()["model"], "mistral-large-latest");
}

/// Sends a request with these open options. It ends with this error, and nothing is sent.
fn assert_refused(extra: Value, names: &str) {
    for delivery in [Delivery::Whole, Delivery::Streamed] {
        let server = Server::default();
        let request = hello(open(extra.clone())).with_delivery(delivery);
        let error = send(&client_of(&server), request).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::InvalidValue);
        let expected = format!(
            "Mistral transport arguments cannot be supplied per call: {names}. Configure the client instead."
        );
        assert_eq!(error.message(), expected);
        assert_eq!(server.requests().len(), 0);
    }
}

#[test]
fn test_get_response_rejects_per_call_transport_arguments() {
    for (name, value) in [
        ("http_headers", json!({"X-Test-Override": "value"})),
        ("retries", json!({})),
        ("server_url", json!("https://override.example")),
        ("timeout_ms", json!(1000)),
    ] {
        assert_refused(json!({name: value}), name);
        assert_refused(json!({name: null}), name);
    }
}

/// In Rust all open options are in one map.
#[test]
fn test_get_response_rejects_transport_arguments_split_across_options_and_kwargs() {
    let extra = json!({
        "server_url": "https://override.example", "http_headers": {}, "timeout_ms": 1000, "retries": null,
    });
    assert_refused(extra, "http_headers, retries, server_url, timeout_ms");
}
