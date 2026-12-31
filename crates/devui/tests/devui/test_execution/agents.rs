//! Runs of agents.

use agent_framework_core::types::Message;
use agent_framework_devui::run::RunOrder;
use agent_framework_devui::{DevUi, Entity};
use agent_framework_testkit::{Act, ActingAgent};
use serde_json::{Value, json};

use super::{agent_site, whole};
use crate::site::{Site, of_type, types};

const TEXT: &str = "response.output_text.delta";

fn order(input: &str) -> Value {
    json!({ "metadata": { "entity_id": "test_agent" }, "input": input, "stream": false })
}

#[tokio::test]
async fn test_agent_sync_execution() {
    let (site, client) = agent_site();
    let response = whole(&site, order("test data")).await;
    assert_eq!(response["model"], "devui");
    assert_eq!(client.calls(), 1);
}

#[tokio::test]
async fn test_agent_sync_execution_respects_model_field() {
    let (site, _) = agent_site();
    let mut order = order("test data");
    order["model"] = "custom-model-name".into();
    assert_eq!(whole(&site, order).await["model"], "custom-model-name");
}

#[tokio::test]
async fn test_chat_client_receives_correct_messages() {
    let (site, client) = agent_site();
    whole(&site, order("What is 2+2?")).await;
    let requests = client.requests();
    assert_eq!(requests.len(), 1);
    let texts: Vec<String> = requests[0].messages.visible().map(Message::text).collect();
    assert_eq!(texts, ["What is 2+2?"]);
}

#[tokio::test]
async fn test_full_pipeline_agent_events_are_json_serializable() {
    let (site, _) = agent_site();
    // The helper reads each event of the stream as JSON.
    let events = site
        .run("test_agent", json!("Test message for serialization"))
        .await;
    let kinds = types(&events);
    assert_eq!(kinds.first(), Some(&"response.created"));
    assert!(kinds.contains(&TEXT));
    assert_eq!(kinds.last(), Some(&"response.completed"));
}

#[test]
fn test_request_extracts_entity_id_from_metadata() {
    let body = json!({ "metadata": { "entity_id": "my_agent" }, "input": "test" });
    let order = RunOrder::from_json(body).unwrap();
    assert_eq!(order.entity_id.as_deref(), Some("my_agent"));
}

/// An agent that says what it got.
fn echo() -> ActingAgent {
    ActingAgent::new(Act::decide(|request| {
        let texts: Vec<String> = request.input.iter().map(Message::text).collect();
        Act::say(format!("Processed: {}", texts.join(" ")))
    }))
}

#[tokio::test]
async fn test_executor_handles_streaming_agent() {
    let site = Site::new(DevUi::new().entity(Entity::agent(echo()).id("echo")));
    let events = site.run("echo", json!("hello")).await;
    let texts = of_type(&events, TEXT);
    assert_eq!(texts[0]["delta"], "Processed: hello");
}

#[tokio::test]
async fn test_executor_forwards_function_invocation_kwargs_to_run() {
    let values = json!({ "tenantId": "abc123" });
    let cases = [
        (
            json!({ "extra_body": { "function_invocation_kwargs": values } }),
            true,
        ),
        (json!({ "function_invocation_kwargs": values }), true),
        (json!({}), false),
    ];
    for (mut order, has_values) in cases {
        let agent = echo();
        let entity = Entity::agent(agent.clone()).id("recording");
        let site = Site::new(DevUi::new().entity(entity));
        order["metadata"] = json!({ "entity_id": "recording" });
        order["input"] = "Call echo_ctx".into();
        order["stream"] = true.into();
        let events = site.post("/v1/responses", &order).await.events();
        assert_eq!(
            of_type(&events, TEXT)[0]["delta"],
            "Processed: Call echo_ctx"
        );
        let requests = agent.requests();
        assert_eq!(requests.len(), 1);
        let seen = Value::Object(requests[0].values.all_json().clone());
        let expected = if has_values {
            values.clone()
        } else {
            json!({})
        };
        assert_eq!(seen, expected);
    }
}
