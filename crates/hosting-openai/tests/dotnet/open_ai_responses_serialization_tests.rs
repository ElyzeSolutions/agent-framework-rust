//! .NET reads and writes the JSON with classes of its own, and tests them. Here the same JSON goes through the server.

use agent_framework_core::types::{
    AgentResponse, Content, JsonMap, Message, Raw, Role, UsageDetails,
};
use agent_framework_core::{ResponseFormat, ToolChoice};
use agent_framework_hosting_openai::AllowedOptions;
use agent_framework_hosting_openai::responses::{
    ResponseEvents, ResponseHead, ResponsesRun, StepRule, messages_from_responses_input,
    responses_to_run,
};
use agent_framework_testkit::{Act, ActingAgent, agent_update};
use agent_framework_workflows::{DataValue, WorkflowEvent};
use serde_json::{Value, json};

use crate::server::{hosting, id, saying, with_conversations};

fn map(json: Value) -> JsonMap {
    serde_json::from_value(json).unwrap()
}

fn read(body: Value) -> ResponsesRun {
    responses_to_run(&map(body), &AllowedOptions::all()).unwrap()
}

/// The JSON of an answer with these contents.
fn write(contents: Vec<Content>, usage: Option<UsageDetails>) -> Value {
    let mut answer = AgentResponse::new(vec![Message::new(Role::ASSISTANT, contents)]);
    answer.usage_details = usage;
    let mut head = ResponseHead::new("resp_weather", Some("conv_forecast"));
    head.created_at = 1_700_000_000;
    let mut events = ResponseEvents::new(head).full();
    events.finish(Ok(&answer));
    Value::Object(events.answer().clone())
}

/// The first part of an answer of the server with this content.
async fn part_of_answer(content: Content) -> Value {
    let message = Message::new(Role::ASSISTANT, vec![content]);
    let act = Act::Say(Box::new(AgentResponse::new(vec![message])));
    let answer = hosting(ActingAgent::new(act))
        .respond(json!({"input": "Hi"}))
        .await;
    answer["output"][0]["content"][0].clone()
}

fn messages(input: &Value) -> Vec<Message> {
    messages_from_responses_input(input).unwrap()
}

fn refused(input: &Value) -> String {
    messages_from_responses_input(input)
        .unwrap_err()
        .to_json()
        .to_string()
}

#[test]
fn to_response_usage_maps_cached_and_reasoning_tokens() {
    for (cached, reasoning) in [
        (None, None),
        (Some(7), None),
        (None, Some(3)),
        (Some(7), Some(3)),
    ] {
        let mut usage = UsageDetails::new()
            .with(UsageDetails::INPUT, 20)
            .with(UsageDetails::OUTPUT, 8)
            .with(UsageDetails::TOTAL, 28);
        for (name, count) in [
            (UsageDetails::CACHE_READ, cached),
            (UsageDetails::REASONING, reasoning),
        ] {
            if count.is_some() {
                usage.set(name, count);
            }
        }
        let expected = json!({
            "input_tokens": 20,
            "output_tokens": 8,
            "total_tokens": 28,
            // The newest form of the API has the second count, as in Python.
            "input_tokens_details": {"cached_tokens": cached.unwrap_or(0), "cache_write_tokens": 0},
            "output_tokens_details": {"reasoning_tokens": reasoning.unwrap_or(0)},
        });
        let shown = write(vec![Content::text("Ok")], Some(usage));
        for (field, value) in expected.as_object().unwrap() {
            assert_eq!(&shown["usage"][field], value, "{field}");
        }
    }
}

#[test]
fn to_function_tool_call_output_item_resource_preserves_result_or_diagnostic() {
    let result = |text: &str| Content::function_result("call_forecast", text);
    for (content, expected) in [(result(""), ""), (result("forecast"), "forecast")] {
        let item = write(vec![content], None)["output"][0].clone();
        assert_eq!(
            (&item["type"], &item["call_id"]),
            (&json!("function_call_output"), &json!("call_forecast"))
        );
        assert_eq!(item["status"], "completed");
        assert_eq!(
            item["output"][0]["text"].as_str().unwrap_or_default(),
            expected
        );
    }
}

/// .NET writes an empty item for each answer to a request with `reasoning`. Here the item comes with the thoughts of the agent.
#[tokio::test]
async fn to_response_includes_reasoning_item_only_when_requested() {
    let thought = write(
        vec![
            Content::reasoning("Compare."),
            Content::text("Expect rain."),
        ],
        None,
    );
    let plain = write(vec![Content::text("Expect rain.")], None);
    assert_eq!(
        (&plain["id"], &plain["conversation"]["id"]),
        (&json!("resp_weather"), &json!("conv_forecast"))
    );
    assert_eq!(
        (&plain["created_at"], &plain["status"]),
        (&json!(1_700_000_000), &json!("completed"))
    );
    let kinds = |answer: &Value| {
        let items = answer["output"].as_array().unwrap().iter();
        items
            .map(|item| item["type"].as_str().unwrap().to_owned())
            .collect::<Vec<_>>()
    };
    assert_eq!(kinds(&thought), ["reasoning", "message"]);
    assert_eq!(kinds(&plain), ["message"]);
    assert!(id(&thought["output"][0]).starts_with("rs_"));
}

fn part(part: &Value) -> Content {
    let read = messages(&json!([{"role": "user", "content": [part]}]));
    read[0].contents[0].clone()
}

#[tokio::test]
async fn audio_item_converts_to_agent_content_and_back() {
    for (given, kind, written) in [
        ("WAV", "audio/wav", "wav"),
        ("opus", "audio/opus", "opus"),
        ("aac", "audio/aac", "aac"),
        ("flac", "audio/flac", "flac"),
        ("pcm16", "audio/pcm", "pcm16"),
        ("mp3", "audio/mpeg", "mp3"),
    ] {
        let sound =
            json!({"type": "input_audio", "input_audio": {"data": "AQI=", "format": given}});
        let content = part(&sound);
        assert_eq!(content.to_json()["uri"], format!("data:{kind};base64,AQI="));
        let again = part_of_answer(content).await;
        assert_eq!(
            again["input_audio"],
            json!({"data": "AQI=", "format": written})
        );
    }
}

#[tokio::test]
async fn inline_attachment_round_trip_preserves_bytes_and_wire_metadata() {
    for expected in [
        json!({"type": "input_image", "image_url": "data:image/png;base64,AQI=", "detail": "high"}),
        json!({"type": "input_file", "file_data": "data:application/pdf;base64,AQI=", "filename": "notes.pdf"}),
    ] {
        let content = part(&expected);
        assert!(
            content.to_json()["uri"]
                .as_str()
                .unwrap()
                .ends_with("base64,AQI=")
        );
        assert_eq!(part_of_answer(content).await, expected);
    }
}

/// .NET leaves an unknown item out. The agent would then answer a question that is not complete, so Python and Rust refuse it.
#[test]
fn items_deserialize_ignores_unrecognized_discriminator() {
    for item in [
        json!({"type": "future_item", "id": "msg_1"}),
        json!({"type": null, "id": "msg_1"}),
    ] {
        refused(&json!([item]));
    }
}

#[test]
fn items_deserialize_ignores_unknown_type() {
    let error = refused(&json!([{"type": "future_item", "id": "msg_future"}]));
    assert!(error.contains("future_item"), "{error}");
}

#[test]
fn items_deserialize_rejects_missing_discriminator() {
    refused(&json!([{"id": "msg_missing_type"}]));
}

#[test]
fn items_deserialize_rejects_missing_type() {
    refused(&json!([{"id": "msg_previous"}]));
}

#[tokio::test]
async fn conversation_reference_round_trip_uses_object_shape() {
    let site = with_conversations(ActingAgent::saying("Ok"));
    let conversation = site.new_conversation().await;
    for reference in [
        json!(conversation),
        json!({"id": conversation, "metadata": null}),
    ] {
        let answer = site
            .respond(json!({"input": "Find it", "conversation": reference}))
            .await;
        assert_eq!(answer["conversation"], json!({"id": conversation}));
    }
}

#[tokio::test]
async fn conversation_reference_array_reports_invalid_shape() {
    let body = json!({"input": "Find it", "conversation": []});
    let error = saying("Ok").post("/responses", &body).await.error(400);
    assert!(error.contains("conversation"), "{error}");
}

#[tokio::test]
async fn items_round_trip_preserves_typed_tool_payload() {
    let site = with_conversations(ActingAgent::saying("Ok"));
    let path = format!("/conversations/{}/items", site.new_conversation().await);
    for item in [
        json!({"type": "function_call", "call_id": "call_weather", "name": "lookup_weather", "arguments": "{\"city\":\"Oslo\"}"}),
        json!({"type": "function_call_output", "call_id": "call_weather", "output": "Sunny"}),
    ] {
        let added = site.post(&path, &json!({"items": [item]})).await.json()["data"][0].clone();
        let read = site.get(&format!("{path}/{}", id(&added))).await.json();
        for (field, value) in item.as_object().unwrap() {
            assert_eq!(&read[field], value, "{field}");
        }
    }
}

#[test]
fn message_items_round_trip_preserves_role_and_text() {
    for role in ["user", "assistant", "system", "developer"] {
        let read =
            messages(&json!([{"type": "message", "role": role, "content": "Check the forecast."}]));
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].role.as_str(), role);
        assert_eq!(read[0].contents[0].as_text(), Some("Check the forecast."));
    }
}

#[test]
fn message_items_round_trip_preserves_multipart_content() {
    let read = messages(&json!([{"type": "message", "role": "user", "content": [
        {"type": "input_text", "text": "Describe the diagram using the notes."},
        {"type": "input_image", "image_url": "https://example.com/diagram.png", "detail": "low"},
        {"type": "input_file", "file_id": "file_notes"},
    ]}]));
    let contents = &read[0].contents;
    assert_eq!(
        contents[0].as_text(),
        Some("Describe the diagram using the notes.")
    );
    assert_eq!(
        contents[1].to_json()["uri"],
        "https://example.com/diagram.png"
    );
    assert_eq!(contents[2].to_json()["file_id"], "file_notes");
}

#[test]
fn function_items_to_chat_messages_preserves_arguments_and_call_id() {
    let arguments = "{\"city\":\"Oslo\",\"days\":2,\"metric\":true,\"alerts\":false,\"locale\":null,\"hours\":[9,12]}";
    let read = messages(&json!([
        {"type": "function_call", "id": "msg_call", "call_id": "call_weather", "name": "lookup_weather", "arguments": arguments},
        {"type": "function_call_output", "id": "msg_output", "call_id": "call_weather", "output": "Sunny"},
    ]));
    assert_eq!(
        (&read[0].role, &read[1].role),
        (&Role::ASSISTANT, &Role::TOOL)
    );
    let call = read[0].contents[0].as_function_call().unwrap();
    assert_eq!(
        (call.name.as_str(), call.call_id.as_str()),
        ("lookup_weather", "call_weather")
    );
    let given = read[0].contents[0].to_json()["arguments"].clone();
    let given: Value = serde_json::from_str(given.as_str().unwrap()).unwrap();
    assert_eq!(given, serde_json::from_str::<Value>(arguments).unwrap());
    let result = read[1].contents[0].to_json();
    assert_eq!(result["call_id"], "call_weather");
    assert!(result.contains_key("result"));
}

#[test]
fn message_items_deserialize_rejects_invalid_role() {
    let error = refused(&json!([{"type": "message", "content": "Hello"}]));
    assert!(error.contains("role"), "{error}");
    let error = refused(&json!([{"type": "message", "role": "observer", "content": "Hello"}]));
    assert!(error.contains("role"), "{error}");
}

fn basic() -> Value {
    json!({"model": "gpt-4o-mini", "input": "Hello, how are you?", "max_output_tokens": 100})
}

fn with(more: Value) -> Value {
    let mut body = map(basic());
    body.extend(map(more));
    Value::Object(body)
}

#[test]
fn deserialize_basic_request_success() {
    let run = read(basic());
    assert_eq!(
        run.messages[0].contents[0].as_text(),
        Some("Hello, how are you?")
    );
    assert_eq!(run.options.model.as_deref(), Some("gpt-4o-mini"));
    assert_eq!(run.options.max_tokens, Some(100));
}

#[test]
fn deserialize_streaming_request_has_stream_flag() {
    assert!(read(with(json!({"stream": true}))).stream);
    assert!(!read(basic()).stream);
}

#[test]
fn deserialize_metadata_request_has_all_parameters() {
    let run = read(with(json!({
        "temperature": 0.7,
        "top_p": 0.9,
        "metadata": {"user_id": "test_user_123", "purpose": "conformance_test"},
        "instructions": "Respond in a friendly, educational tone.",
    })));
    let options = run.options;
    assert_eq!((options.temperature, options.top_p), (Some(0.7), Some(0.9)));
    assert_eq!(options.metadata["user_id"], "test_user_123");
    let shown = format!("{:?}", options.instructions);
    assert!(
        shown.contains("Respond in a friendly, educational tone."),
        "{shown}"
    );
}

#[test]
fn deserialize_tool_call_request_has_tool_definitions() {
    let tool = json!({"type": "function", "name": "get_weather", "description": "Get the weather", "parameters": {"type": "object"}});
    let options = read(with(json!({"tools": [tool], "tool_choice": "auto"}))).options;
    assert_eq!(options.tools[0].name(), "get_weather");
    assert_eq!(options.tool_choice, Some(ToolChoice::AUTO));
}

fn picture(stream: bool) -> ResponsesRun {
    read(
        json!({"stream": stream, "input": [{"type": "message", "role": "user", "content": [
            {"type": "input_text", "text": "What's in this image?"},
            {"type": "input_image", "image_url": "https://example.com/boardwalk.jpg"},
        ]}]}),
    )
}

#[test]
fn deserialize_image_input_request_has_image_data() {
    let run = picture(false);
    assert_eq!(
        run.messages[0].contents[1].to_json()["uri"],
        "https://example.com/boardwalk.jpg"
    );
}

#[test]
fn deserialize_image_input_streaming_request_has_stream_and_image() {
    let run = picture(true);
    assert!(run.stream);
    assert_eq!(run.messages[0].contents.len(), 2);
}

fn person(stream: bool) -> ResponsesRun {
    let format = json!({"type": "json_schema", "name": "person", "strict": true, "schema": {"type": "object"}});
    read(with(json!({"stream": stream, "text": {"format": format}})))
}

/// `text` goes to the model as it is, because it has more than the format.
#[test]
fn deserialize_json_output_request_has_json_schema() {
    let options = person(false).options;
    assert_eq!(options.extra["text"]["format"]["name"], "person");
    assert_eq!(options.response_format, None::<ResponseFormat>);
}

#[test]
fn deserialize_json_output_streaming_request_has_json_schema_and_stream() {
    let run = person(true);
    assert!(run.stream);
    assert_eq!(run.options.extra["text"]["format"]["strict"], true);
}

#[test]
fn deserialize_reasoning_request_has_reasoning_configuration() {
    let run = read(with(json!({"reasoning": {"effort": "medium"}})));
    assert_eq!(run.options.extra["reasoning"], json!({"effort": "medium"}));
}

#[test]
fn deserialize_reasoning_streaming_request_has_reasoning_and_stream() {
    let run = read(with(
        json!({"reasoning": {"effort": "medium"}, "stream": true}),
    ));
    assert!(run.stream);
    assert_eq!(run.options.extra["reasoning"], json!({"effort": "medium"}));
}

#[tokio::test]
async fn deserialize_create_response_with_logprobs_round_trips_fields() {
    let options = read(with(
        json!({"include": ["message.output_text.logprobs"], "top_logprobs": 3}),
    ))
    .options;
    assert_eq!(options.extra["top_logprobs"], 3);
    assert_eq!(
        options.extra["include"],
        json!(["message.output_text.logprobs"])
    );
}

#[tokio::test]
async fn deserialize_invalid_input_object_throws_helpful_exception() {
    let body = json!({"model": "gpt-4o-mini", "input": {"input": "test"}});
    let error = saying("Ok").post("/responses", &body).await.error(400);
    assert!(error.contains("input"), "{error}");
}

#[test]
fn to_function_tool_call_item_resource_non_ascii_arguments_preserves_characters() {
    let arguments = "{\"query\":\"北京の天気 – café\"}";
    let call = Content::function_call("call_1", "search", arguments);
    assert_eq!(write(vec![call], None)["output"][0]["arguments"], arguments);
}

/// .NET writes these signs in another form. JSON does not need it, and an answer is never a part of a web page.
#[tokio::test]
async fn to_function_tool_call_item_resource_html_sensitive_arguments_escapes_characters() {
    let arguments = "{\"html\":\"<script>alert('x') & more</script>\"}";
    let call = Content::function_call("call_1", "render", arguments);
    let update = agent_update(Some("m"), vec![call]);
    let agent = ActingAgent::new(Act::Stream(vec![update]));
    let answer = hosting(agent)
        .post("/responses", &json!({"input": "Hi"}))
        .await;
    assert_eq!(answer.headers["content-type"], "application/json");
    assert_eq!(answer.json()["output"][0]["arguments"], arguments);
}

/// The item keeps the result of the step, and it is no message for the agent when a caller sends it back.
#[test]
fn executor_action_round_trip_preserves_workflow_result() {
    let event = WorkflowEvent::ExecutorCompleted {
        executor_id: "summarize".into(),
        data: vec![DataValue::json(json!({"summary": "Sunny"}))],
    };
    let mut head = ResponseHead::new("resp_weather", None);
    head.created_at = 1_700_000_000;
    let mut events = ResponseEvents::new(head).with_steps(StepRule::ShowResults);
    let mut update = agent_update(None, Vec::new());
    update.raw = Raw::new(event);
    events.update(&update).unwrap();
    events.finish(Ok(&AgentResponse::default()));
    let item = &events.answer()["output"][0];
    let expected = json!({
        "type": "executor_action",
        "id": item["id"],
        "executor_id": "summarize",
        "status": "completed",
        "result": {"summary": "Sunny"},
        "created_at": item["created_at"],
    });
    assert_eq!(*item, expected);
    assert!(item["id"].is_string() && item["created_at"].is_i64());

    let question = json!({"role": "user", "content": "And tomorrow?"});
    let messages = messages_from_responses_input(&json!([item, question])).unwrap();
    let texts: Vec<_> = messages.iter().map(Message::text).collect();
    assert_eq!(texts, ["And tomorrow?"]);
    messages_from_responses_input(&json!([item])).unwrap_err();
}
