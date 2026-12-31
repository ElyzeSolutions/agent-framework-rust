use agent_framework_core::types::{AgentResponse, AgentResponseUpdate};
use agent_framework_core::{AgentExt, ChatOptions, ResponseFormat};
use agent_framework_github_copilot::CopilotOptions;
use agent_framework_testkit::in_time;
use schemars::JsonSchema;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::common::{FakeCopilot, Step, delta, delta_of, event, idle, inner, message, stream};

#[derive(Debug, PartialEq, Deserialize, JsonSchema)]
struct Answer {
    value: i64,
}

fn asks_for(format: ResponseFormat) -> ChatOptions {
    ChatOptions {
        response_format: Some(format),
        ..ChatOptions::default()
    }
}

fn schema() -> Value {
    json!({
        "type": "object",
        "properties": { "value": { "type": "integer" } },
        "required": ["value"],
    })
}

/// The schema that Copilot gets.
fn sent(fake: &FakeCopilot) -> Value {
    fake.sent("session.send")[0]["responseFormat"]["jsonSchema"]["schema"].clone()
}

async fn stream_value(fake: &FakeCopilot) -> (String, AgentResponse) {
    let agent = fake.agent();
    let run = agent
        .run("Hi")
        .options(asks_for(ResponseFormat::of::<Answer>()));
    let (parts, answer) = in_time(stream(run)).await.unwrap();
    (
        parts.iter().map(AgentResponseUpdate::text).collect(),
        answer,
    )
}

fn value(answer: &AgentResponse) -> i64 {
    answer.parse::<Answer>().unwrap().unwrap().value
}

#[tokio::test]
async fn test_run_passes_response_format_as_response_schema() {
    let fake = FakeCopilot::saying([message(r#"{"value": 42}"#), idle()]);
    let agent = fake.agent();
    let format = ResponseFormat::of::<Answer>();
    let ResponseFormat::JsonSchema(expected) = &format else {
        panic!("a type has a schema");
    };
    let expected = expected.schema.as_ref().clone();
    let run = agent.run("What is 19 + 23?").options(asks_for(format));
    let answer = in_time(run).await.unwrap();
    assert_eq!(sent(&fake), expected);
    assert_eq!(value(&answer), 42);
}

#[tokio::test]
async fn test_run_uses_default_options_response_format() {
    let fake = FakeCopilot::saying([message(r#"{"value": 7}"#), idle()]);
    let options = CopilotOptions {
        response_format: Some(ResponseFormat::Other(schema().as_object().unwrap().clone())),
        ..CopilotOptions::default()
    };
    let agent = fake.builder().options(options).build().unwrap();
    let answer = in_time(agent.run("Hi")).await.unwrap();
    assert_eq!(sent(&fake), schema());
    assert!(!fake.created().to_string().contains("responseFormat"));
    assert_eq!(value(&answer), 7);
}

#[tokio::test]
async fn test_run_accepts_json_schema_mapping() {
    let fake = FakeCopilot::saying([message(r#"{"value": 1}"#), idle()]);
    let agent = fake.agent();
    let format = ResponseFormat::Other(schema().as_object().unwrap().clone());
    let answer = in_time(agent.run("Hi").options(asks_for(format)))
        .await
        .unwrap();
    assert_eq!(sent(&fake), schema());
    assert_eq!(
        answer.parse::<Value>().unwrap(),
        Some(json!({ "value": 1 }))
    );
}

#[tokio::test]
async fn test_run_without_response_format_sends_no_schema() {
    let fake = FakeCopilot::usual();
    in_time(fake.agent().run("Hi")).await.unwrap();
    assert_eq!(fake.sent("session.send")[0].get("responseFormat"), None);
}

/// The names of the fields on the wire are the ones of the schema, also when the type has other ones.
#[tokio::test]
async fn test_run_parses_aliased_model_by_alias() {
    #[derive(Deserialize, JsonSchema)]
    struct Aliased {
        #[serde(rename = "itemCount")]
        item_count: i64,
    }
    let fake = FakeCopilot::saying([message(r#"{"itemCount": 3}"#), idle()]);
    let agent = fake.agent();
    let run = agent
        .run("Hi")
        .options(asks_for(ResponseFormat::of::<Aliased>()));
    let answer = in_time(run).await.unwrap();
    assert!(sent(&fake)["properties"].get("itemCount").is_some());
    let value: Aliased = answer.parse().unwrap().unwrap();
    assert_eq!(value.item_count, 3);
}

#[derive(Deserialize, JsonSchema)]
struct Defaulted {
    #[serde(default, rename = "itemCount")]
    item_count: i64,
}

#[tokio::test]
async fn test_run_keeps_provider_value_for_defaulted_aliased_field() {
    let fake = FakeCopilot::saying([message(r#"{"itemCount": 3}"#), idle()]);
    let agent = fake.agent();
    let run = agent
        .run("Hi")
        .options(asks_for(ResponseFormat::of::<Defaulted>()));
    let answer = in_time(run).await.unwrap();
    let value: Defaulted = answer.parse().unwrap().unwrap();
    assert_eq!(value.item_count, 3);
}

#[tokio::test]
async fn test_streaming_keeps_provider_value_for_defaulted_aliased_field() {
    let fake = FakeCopilot::saying([delta(r#"{"itemCount": 3}"#), idle()]);
    let agent = fake.agent();
    let run = agent
        .run("Hi")
        .options(asks_for(ResponseFormat::of::<Defaulted>()));
    let (_, answer) = in_time(stream(run)).await.unwrap();
    let value: Defaulted = answer.parse().unwrap().unwrap();
    assert_eq!(value.item_count, 3);
}

#[tokio::test]
async fn test_streaming_value_ignores_trailing_subagent_text() {
    let fake = FakeCopilot::saying([
        delta_of("root", r#"{"value": 9}"#),
        inner(delta_of("child", "child chatter")),
        idle(),
    ]);
    let (text, answer) = stream_value(&fake).await;
    assert!(text.contains("child chatter"));
    assert_eq!(value(&answer), 9);
}

#[tokio::test]
async fn test_streaming_ignores_subagent_idle_before_root_answer() {
    let fake = FakeCopilot::saying([
        delta_of("pre", "preamble"),
        inner(idle()),
        delta_of("root", r#"{"value": 11}"#),
        idle(),
    ]);
    let (text, answer) = stream_value(&fake).await;
    assert!(text.contains(r#"{"value": 11}"#));
    assert_eq!(value(&answer), 11);
}

#[tokio::test]
async fn test_streaming_ignores_events_from_an_earlier_request() {
    let fake = FakeCopilot::saying([
        delta_of("old", r#"{"value": 1}"#).into(),
        idle().into(),
        Step::Echo,
        delta_of("new", r#"{"value": 2}"#).into(),
        idle().into(),
    ]);
    let (text, answer) = stream_value(&fake).await;
    assert_eq!(text, r#"{"value": 2}"#);
    assert_eq!(value(&answer), 2);
}

#[tokio::test]
async fn test_streaming_rejects_aborted_root_idle() {
    let aborted = event("session.idle", &json!({ "aborted": true }));
    let fake = FakeCopilot::saying([delta(r#"{"value": 1}"#), aborted]);
    let agent = fake.agent();
    let run = agent
        .run("Hi")
        .options(asks_for(ResponseFormat::of::<Answer>()));
    let error = in_time(stream(run)).await.unwrap_err();
    assert!(error.to_string().contains("aborted"), "{error}");
}

#[tokio::test]
async fn test_streaming_ignores_autopilot_idle_until_final_response() {
    let fake = FakeCopilot::saying([
        delta_of("m1", r#"{"value": 1}"#),
        event("session.idle", &json!({ "mode": "autopilot" })),
        delta_of("m2", r#"{"value": 2}"#),
        idle(),
    ]);
    let (_, answer) = stream_value(&fake).await;
    assert_eq!(value(&answer), 2);
}

#[tokio::test]
async fn test_streaming_passes_response_format_and_parses_value() {
    let fake = FakeCopilot::saying([delta(r#"{"value": "#), delta("5}"), idle()]);
    let (_, answer) = stream_value(&fake).await;
    let properties = &sent(&fake)["properties"];
    assert_eq!(properties["value"]["type"], "integer");
    assert_eq!(value(&answer), 5);
}
