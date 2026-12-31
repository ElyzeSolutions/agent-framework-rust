//! `ChatClientStructuredOutputExtensionsTests.cs`, for a client without an agent.

use agent_framework_core::types::{ChatResponse, Content, Message, Role};
use agent_framework_core::{
    ChatClient as _, ChatOptions, ChatRequest, JsonSchemaFormat, ResponseFormat, schema_of,
};
use agent_framework_testkit::{FakeClient, in_time, say};
use serde::Deserialize;
use serde_json::json;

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

/// The value in the field `data`. A client gives the whole answer, and only a run of an agent takes the value out by itself.
#[derive(Deserialize)]
struct InData<T> {
    data: T,
}

/// Asks for a type that is no object, and gives the schema that the model got and the value.
async fn asked<T>(answer: &str) -> (serde_json::Value, T)
where
    T: serde::de::DeserializeOwned + schemars::JsonSchema,
{
    let client = FakeClient::new([say(answer)]);
    let (format, is_wrapped) = JsonSchemaFormat::of::<T>().in_object();
    assert!(is_wrapped);
    let options = ChatOptions {
        response_format: Some(ResponseFormat::JsonSchema(format)),
        ..ChatOptions::default()
    };
    let history = vec![Message::user("Hello")];
    let request = ChatRequest::new(history.clone(), options);
    let response = in_time(client.respond(request).finish()).await.unwrap();

    let request = client.requests().pop().unwrap();
    let sent: Vec<_> = request.messages.visible().cloned().collect();
    assert_eq!(sent, history);
    let Some(ResponseFormat::JsonSchema(format)) = request.options.response_format else {
        panic!("{:?}", request.options.response_format);
    };
    let value: InData<T> = response.parse().unwrap().unwrap();
    ((*format.schema).clone(), value.data)
}

#[tokio::test]
async fn wraps_non_object_values_in_data_property() {
    let (schema, number) = asked::<i32>(r#"{"data": 123}"#).await;
    assert_eq!(number, 123);
    assert_eq!(schema["type"], "object");
    assert_eq!(schema["properties"]["data"]["type"], "integer");
    assert_eq!(schema["required"], json!(["data"]));
    assert_eq!(schema["additionalProperties"], false);
}

#[tokio::test]
async fn can_use_native_structured_output_with_array() {
    let answer = r#"{"data": [{"id": 1, "full_name": "Tigger", "species": "Tiger"}]}"#;
    let (schema, animals) = asked::<Vec<Animal>>(answer).await;
    assert_eq!(schema["properties"]["data"]["type"], "array");
    assert_eq!(animals.len(), 1);
    assert_eq!(animals[0].full_name.as_deref(), Some("Tigger"));
    assert_eq!(animals[0].species, Species::Tiger);
}
