//! `ServedModelPolicyTests.cs`: the model that really answered.

use agent_framework_core::ChatOptions;
use agent_framework_foundry::{FoundryChatClient, FoundryProject};
use agent_framework_transport::{
    Body, BoxFuture, Transport, TransportError, TransportRequest, TransportResponse,
};
use http::{HeaderMap, HeaderValue, StatusCode};
use serde_json::json;

use crate::agents::answered;
use crate::foundry::send;
use crate::requests::hello;

struct Served(&'static str);

impl Transport for Served {
    fn send(
        &self,
        _: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        let mut headers = HeaderMap::new();
        headers.insert("x-ms-served-model", HeaderValue::from_static(self.0));
        let body = Body::full(answered("a", json!({"model": "fake"})).to_string());
        let answer = TransportResponse::new(StatusCode::OK, headers, body);
        Box::pin(async { Ok(answer) })
    }
}

#[test]
fn process_async_header_with_surrounding_whitespace_trims_value_async() {
    let project = FoundryProject::from_transport(Served("  gpt-5-nano-2025-08-07  "));
    let client = FoundryChatClient::builder().model("m").project(project);
    let answer = send(&client.build().unwrap(), hello(ChatOptions::default())).unwrap();
    assert_eq!(answer.model.as_deref(), Some("gpt-5-nano-2025-08-07"));
}
