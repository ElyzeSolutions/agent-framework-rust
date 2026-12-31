//! Settings.

use agent_framework_core::{ChatOptions, Delivery};

use super::*;

#[tokio::test]
async fn test_initialization_with_agent_only() {
    let agent = FakeAgent::saying("Hi");
    events(&executor(&agent), context("Hello")).await;
    let request = &agent.requests()[0];
    assert_eq!(request.delivery, Delivery::Whole);
    assert_eq!(request.options.temperature, None);
    assert_eq!(request.values.all_json().len(), 0);
}

#[tokio::test]
async fn test_initialization_with_stream_and_kwargs() {
    let agent = FakeAgent::saying("Hi");
    let options = ChatOptions {
        temperature: Some(0.5),
        ..ChatOptions::default()
    };
    let builder = A2AExecutor::builder(agent.clone()).stream(true);
    let executor = builder.options(options).build().unwrap();
    events(&executor, context("Hello")).await;
    let request = &agent.requests()[0];
    assert_eq!(request.delivery, Delivery::Streamed);
    assert_eq!(request.options.temperature, Some(0.5));
}
