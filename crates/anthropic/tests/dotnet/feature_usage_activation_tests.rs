//! `FeatureUsageActivationTests.cs` of the project for Anthropic. The number is the one of Python: 57, not 55.

use agent_framework_core::telemetry::FreshProcess;
use agent_framework_core::types::Message;
use agent_framework_core::{ChatClient as _, ChatOptions, ChatRequest, Delivery};

use crate::requests::{Service, client_of};

const ANTHROPIC: &str = "v1.200000000000000";

fn request(delivery: Delivery) -> ChatRequest {
    ChatRequest::new(vec![Message::user("Hello")], ChatOptions::default()).with_delivery(delivery)
}

#[tokio::test]
async fn non_streaming_execution_marks_anthropic_feature_usage_async() {
    let process = FreshProcess::start();
    let client = client_of(&Service::new());
    assert_eq!(process.token(), None);
    let answer = client.respond(request(Delivery::Whole)).finish().await;
    answer.unwrap();
    assert_eq!(process.token().as_deref(), Some(ANTHROPIC));
}

#[tokio::test]
async fn streaming_execution_is_cold_and_marks_anthropic_feature_usage_async() {
    let process = FreshProcess::start();
    let service = Service::new();
    let stream = client_of(&service).respond(request(Delivery::Streamed));
    assert_eq!(service.requests().len(), 0);
    assert_eq!(process.token(), None);
    // The answer of this service is no stream. The request went out, and only that counts.
    let _ = stream.finish().await;
    assert_eq!(service.requests().len(), 1);
    assert_eq!(process.token().as_deref(), Some(ANTHROPIC));
}
