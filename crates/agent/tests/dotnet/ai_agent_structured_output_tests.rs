use std::sync::Arc;

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{AgentResponse, Error, ErrorKind};
use agent_framework_core::{AgentExt as _, JsonSchemaFormat, ResponseFormat, TypedAnswer};
use agent_framework_testkit::{FakeClient, in_time, say};
use schemars::JsonSchema;
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};

use crate::support::last;

#[derive(Debug, PartialEq, Deserialize, JsonSchema)]
enum Species {
    Tiger,
    Walrus,
}

#[derive(Debug, PartialEq, Deserialize, JsonSchema)]
struct Animal {
    id: i64,
    full_name: String,
    species: Species,
}

const TIGER: &str = r#"{"id": 1, "full_name": "Tigger", "species": "Tiger"}"#;

fn tiger() -> Animal {
    Animal {
        id: 1,
        full_name: "Tigger".to_owned(),
        species: Species::Tiger,
    }
}

/// Asks for a value while the model says this text. Gives the schema of the request too.
async fn ask<T>(text: &str) -> (Result<TypedAnswer<T>, Error>, Value)
where
    T: DeserializeOwned + JsonSchema + 'static,
{
    let client = FakeClient::new([say(text)]);
    let agent = ChatAgent::builder(client.clone()).build().unwrap();
    let answer = in_time(agent.run("Give me one").typed::<T>()).await;
    let format = last(&client).options.response_format;
    let Some(ResponseFormat::JsonSchema(format)) = format else {
        panic!("{format:?}");
    };
    (answer, Value::clone(&format.schema))
}

async fn value<T: DeserializeOwned + JsonSchema + 'static>(text: &str) -> T {
    ask(text).await.0.unwrap().value.unwrap()
}

/// The schema of the value must be in the field `data` of an object.
async fn assert_wrapped<T: DeserializeOwned + JsonSchema + 'static>(text: &str, inner: Value) {
    let (_, schema) = ask::<T>(text).await;
    let expected = json!({
        "type": "object",
        "properties": {"data": inner},
        "required": ["data"],
        "additionalProperties": false,
    });
    assert_eq!(schema, expected);
}

#[tokio::test]
async fn run_async_generic_with_object_type_does_not_wrap_schema_async() {
    let (_, schema) = ask::<Animal>(TIGER).await;
    assert_eq!(schema, *JsonSchemaFormat::of::<Animal>().schema);
    assert_eq!(schema["properties"]["id"]["type"], "integer");
}

#[tokio::test]
async fn run_async_generic_with_primitive_type_wraps_schema_async() {
    assert_wrapped::<i64>(
        r#"{"data": 42}"#,
        json!({"type": "integer", "title": "int64"}),
    )
    .await;
}

#[tokio::test]
async fn run_async_generic_with_array_type_wraps_schema_async() {
    let inner = json!({"type": "array", "items": {"type": "string"}, "title": "Array_of_string"});
    assert_wrapped::<Vec<String>>(r#"{"data": ["a"]}"#, inner).await;
}

#[tokio::test]
async fn run_async_generic_with_enum_type_wraps_schema_async() {
    let inner = json!({"type": "string", "enum": ["Tiger", "Walrus"], "title": "Species"});
    assert_wrapped::<Species>(r#"{"data": "Tiger"}"#, inner).await;
}

#[tokio::test]
async fn run_async_generic_primitive_end_to_end_wraps_and_deserializes_correctly_async() {
    assert_eq!(value::<i64>(r#"{"data": 123}"#).await, 123);
}

#[tokio::test]
async fn run_async_generic_array_end_to_end_wraps_and_deserializes_correctly_async() {
    let names: Vec<String> = value(r#"{"data": ["a", "b", "c"]}"#).await;
    assert_eq!(names, ["a", "b", "c"]);
    // The items of a list keep their schema: the reference starts at the new root.
    let (animals, schema) = ask::<Vec<Animal>>(&format!(r#"{{"data": [{TIGER}]}}"#)).await;
    assert_eq!(animals.unwrap().value, Some(vec![tiger()]));
    let item = schema["properties"]["data"]["items"]["$ref"].as_str();
    let place = item.unwrap().strip_prefix('#').unwrap();
    assert_eq!(schema.pointer(place).unwrap()["type"], "object");
}

#[tokio::test]
async fn run_async_generic_enum_end_to_end_wraps_and_deserializes_correctly_async() {
    assert_eq!(
        value::<Species>(r#"{"data": "Walrus"}"#).await,
        Species::Walrus
    );
}

#[tokio::test]
async fn run_async_generic_object_end_to_end_no_wrapping_and_deserializes_correctly_async() {
    /// Its own field has the name of the wrapper.
    #[derive(Debug, PartialEq, Deserialize, JsonSchema)]
    struct Packet {
        data: i64,
    }
    assert_eq!(value::<Animal>(TIGER).await, tiger());
    assert_eq!(value::<Packet>(r#"{"data": 7}"#).await, Packet { data: 7 });
}

#[test]
fn wrap_non_object_schema_with_alternate_root_preserves_schema_and_metadata() {
    for inner in [
        json!({"anyOf": [{"type": "string"}, {"type": "integer"}]}),
        json!({"type": ["object", "null"]}),
        json!(true),
    ] {
        let format = JsonSchemaFormat {
            description: Some("The requested answer.".to_owned()),
            ..JsonSchemaFormat::new("answer", inner.clone())
        };
        let (wrapped, is_wrapped) = format.clone().in_object();
        assert!(is_wrapped);
        assert_eq!(wrapped.name, format.name);
        assert_eq!(wrapped.description, format.description);
        assert_eq!(wrapped.schema["type"], "object");
        assert_eq!(wrapped.schema["additionalProperties"], false);
        assert_eq!(wrapped.schema["required"], json!(["data"]));
        assert_eq!(wrapped.schema["properties"]["data"], inner);
    }
    // A type that contains itself.
    let tree = json!({"type": "array", "items": {"$ref": "#"}, "$defs": {"x": {"$ref": "#"}}});
    let (wrapped, _) = JsonSchemaFormat::new("tree", tree).in_object();
    let root = json!({"$ref": "#/properties/data"});
    assert_eq!(wrapped.schema["properties"]["data"]["items"], root);
    assert_eq!(wrapped.schema["$defs"]["x"], root);
    let object = JsonSchemaFormat::new("object", json!({"type": "object"}));
    let (same, is_wrapped) = object.clone().in_object();
    assert!(!is_wrapped && Arc::ptr_eq(&same.schema, &object.schema));
}

#[tokio::test]
async fn agent_response_generic_result_falls_back_when_data_property_missing() {
    assert_eq!(value::<i64>("42").await, 42);
    assert_eq!(value::<Vec<i64>>("[4, 2]").await, [4, 2]);
}

#[tokio::test]
async fn agent_response_generic_result_throws_when_deserialized_value_is_null() {
    let error = ask::<Animal>("null").await.0.unwrap_err();
    assert_eq!(error.kind(), ErrorKind::InvalidValue);
    // The caller can still look at the answer.
    assert_eq!(error.detail::<AgentResponse>().unwrap().text(), "null");
    ask::<i64>(r#"{"data": null}"#).await.0.unwrap_err();
    // No text is no error: a call can wait for a person.
    assert_eq!(ask::<Animal>("").await.0.unwrap().value, None);
}
