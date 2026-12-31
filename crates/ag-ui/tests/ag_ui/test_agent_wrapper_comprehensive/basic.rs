//! The options, and runs without a question.

use agent_framework_ag_ui::{
    AgUiAgent, AgUiOptions, ConversationKeeper, PredictState, RequestFacts,
};
use agent_framework_core::Tool;
use agent_framework_core::types::{Error, ErrorKind, JsonMap};
use agent_framework_testkit::{FakeClient, Reply};
use schemars::JsonSchema;

use crate::support::*;

fn hello() -> FakeClient {
    FakeClient::new([says("Hello")])
}

fn write_doc() -> PredictState {
    PredictState::new("document", "write_doc", "content")
}

#[tokio::test]
async fn test_agent_initialization_basic() {
    let agent = screen(&hello(), NO_TOOLS);

    assert_eq!(agent.agent().info().name.as_deref(), Some("test_agent"));
    assert_eq!(agent.options().state_fields(), &JsonMap::new());
    assert_eq!(agent.options().predictions(), []);
}

#[tokio::test]
async fn test_agent_initialization_with_state_schema() {
    let agent = screen_with(&hello(), NO_TOOLS, with_fields(&[("document", "string")]));

    let fields = agent.options().state_fields();
    assert_eq!(as_json(fields), json!({"document": {"type": "string"}}));
}

#[tokio::test]
async fn test_agent_initialization_with_predict_state_config() {
    let agent = screen_with(&hello(), NO_TOOLS, AgUiOptions::new().predict(write_doc()));

    assert_eq!(agent.options().predictions(), [write_doc()]);
}

#[tokio::test]
async fn test_agent_initialization_with_pydantic_state_schema() {
    #[derive(JsonSchema)]
    #[expect(dead_code, reason = "only the schema of the type is read")]
    struct MyState {
        document: String,
        tags: Vec<String>,
    }

    let schema = schemars::schema_for!(MyState).to_value();
    let from_type = AgUiOptions::new().state_of::<MyState>();
    let from_schema = AgUiOptions::new().state_schema(object(&schema));

    assert_eq!(as_json(from_type.state_fields()), schema["properties"]);
    assert_eq!(as_json(from_schema.state_fields()), schema["properties"]);
    assert_eq!(from_type.state_fields().len(), 2);
}

#[tokio::test]
async fn test_run_started_event_emission() {
    let events = play(&screen(&hello(), NO_TOOLS), &user("Hi")).await;

    assert_eq!(events[0]["type"], "RUN_STARTED");
    assert!(events[0]["runId"].is_string());
    assert!(events[0]["threadId"].is_string());
}

#[tokio::test]
async fn test_predict_state_custom_event_emission() {
    let options = AgUiOptions::new()
        .predict(write_doc())
        .predict(PredictState::new("summary", "summarize", "text"));
    let events = play(&screen_with(&hello(), NO_TOOLS, options), &user("Hi")).await;

    let rules = custom(&events, "PredictState");
    assert_eq!(len(&rules), 1);
    let rules = &rules[0]["value"];
    assert_eq!(len(rules), 2);
    assert!(has(
        rules,
        json!({"state_key": "document", "tool": "write_doc", "tool_argument": "content"})
    ));
    assert!(has(
        rules,
        json!({"state_key": "summary", "tool": "summarize", "tool_argument": "text"})
    ));
}

#[tokio::test]
async fn test_usage_content_emits_custom_usage_event() {
    let details =
        json!({"input_token_count": 10, "output_token_count": 4, "total_token_count": 14});
    let usage = json!([{"type": "usage", "usage_details": details}]);
    let client = FakeClient::new([reply(&[usage])]);
    let events = play(&screen(&client, NO_TOOLS), &user("Hi")).await;

    let usage = custom(&events, "usage");
    assert_eq!(len(&usage), 1);
    assert_eq!(usage[0]["value"]["input_token_count"], 10);
    assert_eq!(usage[0]["value"]["output_token_count"], 4);
    assert_eq!(usage[0]["value"]["total_token_count"], 14);
}

#[tokio::test]
async fn test_multimodal_input_is_forwarded_to_agent_run() {
    let client = FakeClient::new([says("Processed multimodal input")]);
    let input = json!({"messages": [{
        "role": "user",
        "content": [
            {"type": "text", "text": "What is in this image?"},
            {
                "type": "image",
                "source": {"type": "url", "url": "https://example.com/cat.png", "mimeType": "image/png"},
            },
        ],
    }]});
    play(&screen(&client, NO_TOOLS), &input).await;

    let messages = model_messages(&client);
    assert_eq!(len(&messages), 1);
    assert_eq!(messages[0]["role"], "user");
    let contents = &messages[0]["contents"];
    assert_eq!(len(contents), 2);
    assert_eq!(contents[0]["type"], "text");
    assert_eq!(contents[0]["text"], "What is in this image?");
    assert_eq!(contents[1]["type"], "uri");
    assert_eq!(contents[1]["uri"], "https://example.com/cat.png");
}

/// The first state of a run with this schema.
async fn first_state(schema: Value, input: &Value) -> Value {
    let options = AgUiOptions::new().state_schema(object(&schema));
    let events = play(&screen_with(&hello(), NO_TOOLS, options), input).await;
    of_type(&events, "STATE_SNAPSHOT")[0]["snapshot"].clone()
}

#[tokio::test]
async fn test_initial_state_snapshot_with_schema() {
    let mut input = user("Hi");
    input["state"] = json!({"document": "Initial content"});
    let state = first_state(json!({"document": {"type": "string"}}), &input).await;

    assert_eq!(state, json!({"document": "Initial content"}));
}

#[tokio::test]
async fn test_state_initialization_object_type() {
    let schema = json!({"recipe": {"type": "object", "properties": {}}});

    assert_eq!(
        first_state(schema, &user("Hi")).await,
        json!({"recipe": {}})
    );
}

#[tokio::test]
async fn test_state_initialization_array_type() {
    let schema = json!({"steps": {"type": "array", "items": {}}});

    assert_eq!(first_state(schema, &user("Hi")).await, json!({"steps": []}));
}

#[tokio::test]
async fn test_run_finished_event_emission() {
    let events = play(&screen(&hello(), NO_TOOLS), &user("Hi")).await;

    assert_eq!(last(&events)["type"], "RUN_FINISHED");
}

#[tokio::test]
async fn test_thread_metadata_tracking() {
    let client = hello();
    let input = json!({
        "messages": [{"role": "user", "content": "Hi"}],
        "thread_id": "test_thread_123",
        "run_id": "test_run_456",
    });
    play(&screen(&client, NO_TOOLS), &input).await;

    let options = format!("{:?}", client.requests()[0].options);
    assert!(!options.contains("test_thread_123") && !options.contains("test_run_456"));
}

#[tokio::test]
async fn test_state_context_injection() {
    let client = hello();
    let mut input = user("Hi");
    input["state"] = json!({"document": "Test content"});
    let options = with_fields(&[("document", "string")]);
    play(&screen_with(&client, NO_TOOLS, options), &input).await;

    let request = &client.requests()[0];
    assert!(!format!("{:?}", request.options).contains("Test content"));
}

#[tokio::test]
async fn test_no_messages_provided() {
    let events = play(&screen(&hello(), NO_TOOLS), &json!({"messages": []})).await;

    assert_eq!(types(&events), ["RUN_STARTED", "RUN_FINISHED"]);
}

#[tokio::test]
async fn test_message_end_event_emission() {
    let client = FakeClient::new([says("Hello world")]);
    let events = types(&play(&screen(&client, NO_TOOLS), &user("Hi")).await);

    let place = |name| events.iter().position(|kind| kind == name).unwrap();
    let ends = events.iter().filter(|kind| *kind == "TEXT_MESSAGE_END");
    assert_eq!(ends.count(), 1);
    assert!(place("TEXT_MESSAGE_END") < place("RUN_FINISHED"));
}

#[tokio::test]
async fn test_error_handling_with_exception() {
    let client = FakeClient::new([Error::new(ErrorKind::ChatClient, "Simulated failure")]);
    let (_, error) = try_play(&screen(&client, NO_TOOLS), &user("Hi"), RequestFacts::new()).await;

    assert!(error.unwrap().to_string().contains("Simulated failure"));
}

#[tokio::test]
async fn test_json_decode_error_in_tool_result() {
    let client = FakeClient::new(Vec::<Reply>::new());
    let result =
        json!({"role": "tool", "content": "invalid json {not valid}", "toolCallId": "call_123"});
    let events = play(&screen(&client, NO_TOOLS), &json!({"messages": [result]})).await;

    assert_eq!(client.calls(), 0);
    let kinds = types(&events);
    assert!(!kinds.iter().any(|kind| kind == "TEXT_MESSAGE_CONTENT"));
    assert!(!kinds.iter().any(|kind| kind.starts_with("TOOL_CALL")));
}

fn in_service_thread() -> (Stub, Value) {
    let updates = json!([{
        "contents": [{"type": "text", "text": "Response"}],
        "response_id": "resp_67890",
        "conversation_id": "conv_12345",
    }]);
    let input =
        json!({"messages": [{"role": "user", "content": "Hi"}], "thread_id": "conv_123456"});
    (Stub::new(&updates), input)
}

#[tokio::test]
async fn test_agent_with_use_service_session_is_false() {
    let (stub, input) = in_service_thread();
    play(&AgUiAgent::new(stub.clone()), &input).await;

    let session = stub.requests()[0].session.clone().unwrap();
    assert_eq!(session.service_id(), None);
}

#[tokio::test]
async fn test_agent_with_use_service_session_is_true() {
    let (stub, input) = in_service_thread();
    let options = AgUiOptions::new().conversation(ConversationKeeper::ServiceThread);
    play(&AgUiAgent::with_options(stub.clone(), options), &input).await;

    let session = stub.requests()[0].session.clone().unwrap();
    assert_eq!(session.service_id(), Some(json!("conv_123456")));
}

#[tokio::test]
async fn test_state_update_end_to_end_via_real_tool_invocation() {
    let schema = json!({"type": "object", "properties": {"city": {"type": "string"}}});
    let weather = Tool::with_schema("get_weather", "", schema, |place: JsonMap, _| async move {
        let city = place["city"].as_str().unwrap().to_owned();
        let weather = json!({"weather": {"city": city, "temperature": 14, "conditions": "foggy"}});
        agent_framework_ag_ui::state_update(format!("Weather in {city}: 14°C foggy"))
            .state(object(&weather))
            .into_content()
    });
    let client = FakeClient::new([
        calls("get_weather", "call-weather-1", r#"{"city": "SF"}"#),
        says("It's 14°C and foggy in SF."),
    ]);
    let agent = screen_with(&client, weather, with_fields(&[("weather", "object")]));
    let input = json!({
        "thread_id": "thread-weather",
        "run_id": "run-weather",
        "messages": [{"role": "user", "content": "What's the weather in SF?"}],
        "state": {"weather": {}},
    });
    let events = play(&agent, &input).await;

    let kinds = types(&events);
    assert!(kinds.iter().any(|kind| kind == "TOOL_CALL_START"));
    let result = kinds.iter().position(|kind| kind == "TOOL_CALL_RESULT");
    let result = result.expect("a result");
    let states = of_type(&slice(&events, result..), "STATE_SNAPSHOT");
    let foggy = json!({"city": "SF", "temperature": 14, "conditions": "foggy"});
    assert_eq!(last(&states)["snapshot"]["weather"], foggy);
    assert_eq!(events[result]["content"], "Weather in SF: 14°C foggy");
}
