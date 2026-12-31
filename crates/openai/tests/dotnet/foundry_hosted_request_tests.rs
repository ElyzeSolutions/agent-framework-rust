//! `FoundryHostedRequestTests.cs`: values that no header can have.

use agent_framework_core::ChatRequest;
use agent_framework_core::types::ErrorKind;
use serde_json::json;

use crate::requests::{Service, client_of, hello, open, send, whole};

/// The value is not trimmed first: then a part of it would go out.
fn nothing_leaves(delivery: impl Fn(ChatRequest) -> ChatRequest) {
    for value in [
        "\0",
        "\r",
        "\n",
        "before\0after",
        "before\rafter",
        "before\nafter",
        " \r ",
        " \n ",
    ] {
        let service = Service::new();
        let options = open(json!({"extra_headers": {"x-user": value}}));
        let error = send(&client_of(&service), delivery(hello(options))).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
        assert!(service.requests().is_empty());
    }
}

#[test]
fn run_async_restored_prohibited_user_identity_does_not_reach_transport_async() {
    nothing_leaves(whole);
}

#[test]
fn run_streaming_async_restored_prohibited_user_identity_does_not_reach_transport_async() {
    nothing_leaves(|request| request);
}
