use agent_framework_agent::ChatAgent;
use agent_framework_core::{AgentExt as _, ChatOptions, ResponseFormat, schema_of};
use agent_framework_testkit::{FakeClient, in_time, say};
use schemars::JsonSchema;
use serde::Deserialize;

use crate::support::last;

#[derive(Debug, PartialEq, Deserialize, JsonSchema)]
struct Animal {
    id: i64,
    full_name: String,
}

#[tokio::test]
async fn run_async_with_generic_type_sets_json_schema_response_format_and_deserializes_result_async()
 {
    let client = FakeClient::new([say(r#"{"id": 1, "full_name": "Tigger"}"#)]);
    let agent = ChatAgent::builder(client.clone()).options(&ChatOptions {
        response_format: Some(ResponseFormat::JsonObject),
        ..ChatOptions::default()
    });
    let agent = agent.build().unwrap();
    let answer = in_time(agent.run("Hello").typed::<Animal>()).await.unwrap();
    let expected = Animal {
        id: 1,
        full_name: "Tigger".to_owned(),
    };
    assert_eq!(answer.value, Some(expected));
    assert_eq!(answer.answer.messages.len(), 1);
    let format = last(&client).options.response_format;
    let Some(ResponseFormat::JsonSchema(format)) = format else {
        panic!("{format:?}");
    };
    assert_eq!(format.name, "Animal");
    assert_eq!(*format.schema, schema_of::<Animal>());
}
