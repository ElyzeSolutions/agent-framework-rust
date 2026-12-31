//! `ChatClientAgentContinuationTokenTests.cs`: a token that was saved as JSON.

use agent_framework_core::ChatOptions;
use agent_framework_core::types::{ChatResponse, ContinuationToken, ErrorKind, Result};
use http::Method;
use serde_json::{Value, json};

use crate::requests::{Service, client_of, hello, send, whole};

/// Asks for the answer of a saved token.
fn resume(service: &Service, saved: &str) -> Result<ChatResponse> {
    let token: ContinuationToken = serde_json::from_str(saved).unwrap();
    let options = ChatOptions {
        continuation_token: Some(token),
        ..ChatOptions::default()
    };
    send(&client_of(service), whole(hello(options)))
}

fn refused(saved: &Value) {
    let service = Service::new();
    let error = resume(&service, &saved.to_string()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    assert!(error.message().contains("response_id"), "{error}");
    assert!(service.requests().is_empty());
}

#[test]
fn from_token_restores_provider_token_without_transcript() {
    let service = Service::new();
    let _ = resume(
        &service,
        r#"{"response_id": "resp_1", "writer_version": "next"}"#,
    );
    let request = service.request();
    assert_eq!(request.method, Method::GET);
    assert_eq!(request.path, "responses/resp_1");
}

#[test]
fn from_token_rejects_missing_provider_token() {
    refused(&json!({"writer_version": "next"}));
}

#[test]
fn from_token_rejects_null_serialized_field_with_field_diagnostic() {
    refused(&json!({"response_id": null}));
}

#[test]
fn from_token_rejects_unusable_stored_data() {
    refused(&json!({}));
    refused(&json!({"type": "DifferentContinuation"}));
    for broken in ["", r#"{"response_id":"#, "[]", "\"resp_1\""] {
        assert!(serde_json::from_str::<ContinuationToken>(broken).is_err());
    }
}
