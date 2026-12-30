//! The client gives the parser all that it must know about the request.

use std::sync::Arc;

use agent_framework_core::types::{ChatResponse, Message, Result};
use agent_framework_core::{ChatClient, ChatOptions, ChatRequest, Delivery};
use agent_framework_openai::client::{Environment, OpenAiChatClient};
use agent_framework_openai::response::{Interrupted, ServiceError};
use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use http::{HeaderMap, HeaderValue, StatusCode};
use serde_json::json;

use crate::answers::{body, delta, run};

struct Service(StatusCode, String);

impl Transport for Service {
    fn send(
        &self,
        _request: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        let mut headers = HeaderMap::new();
        headers.insert("x-request-id", HeaderValue::from_static("req_1"));
        let answer = TransportResponse::new(self.0, headers, Body::full(self.1.clone()));
        Box::pin(async { Ok(answer) })
    }
}

/// Asks a service at an address that many people write wrong at Azure.
fn ask(status: StatusCode, answer: String, options: ChatOptions) -> Result<ChatResponse> {
    let client = OpenAiChatClient::builder()
        .environment(Environment::empty())
        .azure_endpoint("https://example.openai.azure.com/openai/v1")
        .model("test-model")
        .transport(Arc::new(Service(status, answer)))
        .build()
        .unwrap();
    let request = ChatRequest::new(vec![Message::user("Hello")], options);
    let request = request.with_delivery(Delivery::Streamed);
    run(async { client.respond(request).finish().await })
}

#[test]
fn an_answer_without_a_model_has_the_model_of_the_request() {
    let end = json!({"type": "response.completed", "response": {"status": "completed"}});
    let body = body(&[delta("output_text", "msg_1", "12"), end]);
    let answer = ask(StatusCode::OK, body, ChatOptions::default()).unwrap();
    assert_eq!(answer.model.as_deref(), Some("test-model"));
}

/// `store` of the request decides if the next request can continue this answer.
#[test]
fn an_answer_has_a_conversation_only_when_the_service_keeps_it() {
    for (store, expected) in [
        (None, Some("resp_1")),
        (Some(true), Some("resp_1")),
        (Some(false), None),
    ] {
        let end = json!({"id": "resp_1", "status": "completed"});
        let body = body(&[json!({"type": "response.completed", "response": end})]);
        let options = ChatOptions {
            store,
            ..ChatOptions::default()
        };
        let answer = ask(StatusCode::OK, body, options).unwrap();
        assert_eq!(answer.conversation_id.as_deref(), expected);
    }
}

#[test]
fn a_cut_answer_is_an_error_of_the_call() {
    let body = body(&[delta("output_text", "msg_1", "12")]);
    let error = ask(StatusCode::OK, body, ChatOptions::default()).unwrap_err();
    assert_eq!(error.detail::<Interrupted>().unwrap().events, 1);
}

/// The client adds a hint about the address, and the error of the service is still there.
#[test]
fn a_refused_request_keeps_the_error_of_the_service() {
    let body = json!({"error": {"code": "404", "message": "Resource not found"}});
    let status = StatusCode::NOT_FOUND;
    let error = ask(status, body.to_string(), ChatOptions::default()).unwrap_err();
    assert!(error.message().contains("azure_endpoint"), "{error}");
    let cause: &ServiceError = error.downcast_ref().unwrap();
    assert_eq!(cause.status, Some(status));
    assert_eq!(cause.request_id(), Some("req_1"));
}
