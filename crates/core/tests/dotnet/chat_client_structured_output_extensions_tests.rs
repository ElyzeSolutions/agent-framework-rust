//! `ChatClientStructuredOutputExtensionsTests.cs`, for a client without an agent.

use agent_framework_core::types::{ChatResponse, Content, Message, Role};
use agent_framework_core::{ChatClient as _, ChatOptions, ChatRequest, ResponseFormat, schema_of};
use agent_framework_testkit::{FakeClient, in_time, say};
use serde::Deserialize;

#[derive(Debug, PartialEq, Deserialize, schemars::JsonSchema)]
enum Species {
    Bear,
    Tiger,
    Walrus,
}

/// Some test description
#[derive(Debug, PartialEq, Deserialize, schemars::JsonSchema)]
struct Animal {
    id: i32,
    full_name: Option<String>,
    species: Species,
}

#[tokio::test]
async fn success_usage_default() {
    let client = FakeClient::new([say(
        r#"{"id": 1, "full_name": "Tigger", "species": "Tiger"}"#,
    )]);
    let history = vec![Message::user("Hello")];
    let options = ChatOptions {
        response_format: Some(ResponseFormat::of::<Animal>()),
        ..ChatOptions::default()
    };
    let request = ChatRequest::new(history.clone(), options);
    let response = in_time(client.respond(request).finish()).await.unwrap();

    let animal: Animal = response.parse().unwrap().unwrap();
    let wanted = Animal {
        id: 1,
        full_name: Some("Tigger".to_owned()),
        species: Species::Tiger,
    };
    assert_eq!(animal, wanted);
    let request = client.requests().pop().unwrap();
    // The model gets the schema beside the messages, and no message says anything about it.
    let sent: Vec<_> = request.messages.visible().cloned().collect();
    assert_eq!(sent, history);
    let Some(ResponseFormat::JsonSchema(format)) = &request.options.response_format else {
        panic!("{:?}", request.options.response_format);
    };
    assert_eq!(format.name, "Animal");
    assert_eq!(*format.schema, schema_of::<Animal>());
    assert_eq!(format.schema["description"], "Some test description");
}

#[test]
fn failure_usage_null_json() {
    let response = ChatResponse::new(vec![Message::new(
        Role::ASSISTANT,
        vec![Content::text("null")],
    )]);
    response.parse::<Animal>().unwrap_err();
}
