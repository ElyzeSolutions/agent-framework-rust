use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use agent_framework_core::types::{JsonMap, Message};
use agent_framework_core::{ChatOptions, Delivery, Tool, ToolChoice};
use agent_framework_engine::{LoopConfig, LoopRequest, ToolLoop};
use serde_json::{Value, json};

use crate::service::{
    Server, answer, body, call, client_of, event, get_weather, run, say, stream_answer,
    whole_answer, with_tools,
};

fn choosing(choice: ToolChoice) -> Value {
    let options = ChatOptions {
        tool_choice: Some(choice),
        ..with_tools(vec![get_weather()])
    };
    body(options).unwrap()
}

#[test]
fn test_tools_and_tool_choice() {
    let body = choosing(ToolChoice::AUTO);
    assert_eq!(body["tool_choice"], "auto");
    let tools = body["tools"].as_array().unwrap();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["type"], "function");
    assert_eq!(tools[0]["function"]["name"], "get_weather");
    assert_eq!(tools[0]["function"]["description"], "Get the weather.");
}

#[test]
fn test_tool_choice_required_function() {
    let body = choosing(ToolChoice::function("get_weather"));
    let expected = json!({"type": "function", "function": {"name": "get_weather"}});
    assert_eq!(body["tool_choice"], expected);
}

/// A mode that nobody knows is no value in Rust.
#[test]
fn test_tool_preparation_edge_cases() {
    let own = json!({"type": "web_search"});
    let tool = Tool::service(own.as_object().unwrap().clone());
    assert_eq!(body(with_tools(vec![tool])).unwrap()["tools"], json!([own]));
    let only = choosing(ToolChoice::AUTO.only(["lookup"]).unwrap());
    assert_eq!(only["tool_choice"], "auto");
    // Python only writes into the log that Mistral ignores the names. Here the other tools stay out.
    assert_eq!(only.get("tools"), None);
    assert_eq!(choosing(ToolChoice::NONE)["tool_choice"], "none");
    assert_eq!(choosing(ToolChoice::REQUIRED)["tool_choice"], "required");
}

fn ask_for_weather(server: &Server, tool: Tool, delivery: Delivery) -> (String, Vec<Value>) {
    let client = ToolLoop::new(client_of(server), LoopConfig::default()).unwrap();
    let messages = vec![Message::user("Weather in Paris?")];
    let request = LoopRequest::new(messages, with_tools(vec![tool])).with_delivery(delivery);
    let answer = run(async { client.run(request).finish().await.unwrap() });
    let bodies = server.bodies();
    assert_eq!(bodies.len(), 2);
    let messages = bodies[1]["messages"].as_array().unwrap().clone();
    (answer.response.text(), messages)
}

#[test]
fn test_function_invocation_loop() {
    let arguments = json!(r#"{"location": "Paris"}"#);
    let call = call("get_weather", arguments, Some("abc123XYZ"), None);
    let first = answer(json!({"content": null, "tool_calls": [call]}), "tool_calls");
    let second = say("It is sunny in Paris.");
    let server = Server::new([whole_answer(first), whole_answer(second)]);
    let (text, messages) = ask_for_weather(&server, get_weather(), Delivery::Whole);
    assert_eq!(text, "It is sunny in Paris.");
    assert!(messages.iter().any(|message| message["role"] == "tool"));
}

#[test]
fn test_streaming_function_invocation_loop() {
    let first = call("get_weather", json!(r#"{"loc"#), Some("abc123XYZ"), Some(0));
    let second = call("", json!(r#"ation": "Paris"}"#), None, Some(0));
    let server = Server::new([
        stream_answer([
            event(json!({"tool_calls": [first]}), None),
            event(json!({"tool_calls": [second]}), Some("tool_calls")),
        ]),
        stream_answer([event(
            json!({"content": "It is sunny in Paris."}),
            Some("stop"),
        )]),
    ]);
    let executions = Arc::new(AtomicU32::new(0));
    let count = Arc::clone(&executions);
    let weather = move |arguments: JsonMap, _| {
        count.fetch_add(1, Ordering::Relaxed);
        async move { format!("sunny in {}", arguments["location"].as_str().unwrap()) }
    };
    let schema = Value::clone(&get_weather().spec().parameters);
    let tool = Tool::with_schema("get_weather", "Get the weather.", schema, weather);
    let (text, messages) = ask_for_weather(&server, tool, Delivery::Streamed);
    assert_eq!(text, "It is sunny in Paris.");
    assert_eq!(executions.load(Ordering::Relaxed), 1);
    assert_eq!(messages[1]["tool_calls"][0]["id"], "abc123XYZ");
    let expected =
        json!({"role": "tool", "content": "sunny in Paris", "tool_call_id": "abc123XYZ"});
    assert_eq!(messages[2], expected);
}
