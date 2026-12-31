//! Tools and the form of the answer in an agent.

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{AgentResponse, ErrorKind, JsonMap, Result};
use agent_framework_core::{AgentExt as _, ChatOptions, ResponseFormat, Tool, ToolChoice};
use agent_framework_testkit::{FakeTransport, HttpReply};
use serde_json::json;

use crate::service::{BOTH, FakeService, add_call, lazy, run, send, text};

#[derive(Debug, PartialEq, serde::Deserialize, schemars::JsonSchema)]
struct Answer {
    answer: i64,
}

/// Adds two numbers, and counts its calls.
fn add() -> (Tool, std::sync::Arc<std::sync::atomic::AtomicUsize>) {
    let count = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = std::sync::Arc::clone(&count);
    let number = json!({"type": "integer"});
    let schema = json!({
        "type": "object", "properties": {"a": number, "b": number}, "required": ["a", "b"],
    });
    let run = move |arguments: JsonMap, _| {
        seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let sum = arguments["a"].as_i64().unwrap() + arguments["b"].as_i64().unwrap();
        async move { sum }
    };
    (
        Tool::with_schema("add", "Add two integers.", schema, run),
        count,
    )
}

/// Runs an agent with the tool against these answers.
fn ask(
    options: &ChatOptions,
    replies: [HttpReply; 2],
    is_streamed: bool,
    is_enabled: bool,
) -> (Result<AgentResponse>, Vec<serde_json::Value>, usize) {
    let (tool, count) = add();
    let [first, second] = replies;
    let server = FakeTransport::new().reply(first).reply(second);
    let answer = run(async {
        let client = lazy(&FakeService::running(), &server).await;
        let agent = ChatAgent::builder(client).tools(tool);
        let agent = agent.tool_loop(|config| config.is_enabled = is_enabled);
        let agent = agent.build().unwrap();
        let asked = agent.run("What is 2+3?").options(options.clone());
        if is_streamed {
            asked.stream().finish().await
        } else {
            asked.await
        }
    });
    let count = count.load(std::sync::atomic::Ordering::SeqCst);
    (answer, server.bodies(), count)
}

fn automatic() -> [Option<ToolChoice>; 3] {
    let only = ToolChoice::AUTO.only(["add"]).unwrap();
    [None, Some(ToolChoice::AUTO), Some(only)]
}

#[test]
fn test_foundry_local_agent_tool_loop() {
    let choices = automatic().into_iter().chain([Some(ToolChoice::REQUIRED)]);
    for choice in choices {
        for format in [None, Some(ResponseFormat::Text)] {
            for (is_streamed, is_enabled) in
                [(false, false), (false, true), (true, false), (true, true)]
            {
                let options = ChatOptions {
                    tool_choice: choice.clone(),
                    response_format: format.clone(),
                    allow_multiple_tool_calls: Some(false),
                    ..ChatOptions::default()
                };
                let replies = [add_call(is_streamed), text("5", is_streamed)];
                let (answer, bodies, calls) = ask(&options, replies, is_streamed, is_enabled);
                let answer = answer.unwrap();
                let first = &bodies[0];
                assert_eq!(first["tools"][0]["function"]["name"], "add");
                let expected = if choice == Some(ToolChoice::REQUIRED) {
                    "required"
                } else {
                    "auto"
                };
                // Without a choice the service decides, and its default is `auto`.
                let mode = first.get("tool_choice").map_or(json!("auto"), Clone::clone);
                assert_eq!(mode, expected);
                assert_eq!(first["parallel_tool_calls"], false);
                let has_format = |body: &serde_json::Value| body.get("response_format").is_some();
                assert!(!bodies.iter().any(has_format));
                if is_enabled {
                    assert_eq!((calls, bodies.len()), (1, 2));
                    assert_eq!(answer.text(), "5");
                    let messages = bodies[1]["messages"].as_array().unwrap().iter();
                    let results = messages.filter(|message| message["role"] == "tool");
                    let results: Vec<_> = results.collect();
                    let expected =
                        json!({"role": "tool", "tool_call_id": "call-add", "content": "5"});
                    assert_eq!(results, [&expected]);
                } else {
                    assert_eq!((calls, bodies.len()), (0, 1));
                    let mut contents = answer.messages.iter().flat_map(|message| &message.contents);
                    assert!(contents.any(|content| content.as_function_call().is_some()));
                }
            }
        }
    }
}

#[test]
fn test_foundry_local_rejects_automatic_tools_with_structured_output() {
    for choice in automatic() {
        for format in [ResponseFormat::JsonObject, ResponseFormat::of::<Answer>()] {
            for is_streamed in BOTH {
                let options = ChatOptions {
                    tool_choice: choice.clone(),
                    response_format: Some(format.clone()),
                    ..ChatOptions::default()
                };
                let reply = || text("{\"answer\":5}", is_streamed);
                let (answer, bodies, calls) = ask(&options, [reply(), reply()], is_streamed, true);
                let error = answer.unwrap_err();
                assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
                let text = "structured output with automatic tool selection";
                assert!(error.message().contains(text));
                assert_eq!((bodies.len(), calls), (0, 0));
            }
        }
    }
}

#[test]
fn test_foundry_local_structured_output_without_active_tools() {
    for choice in [None, Some(ToolChoice::AUTO), Some(ToolChoice::NONE)] {
        for is_streamed in BOTH {
            let (tool, count) = add();
            let has_tool = choice == Some(ToolChoice::NONE);
            let options = ChatOptions {
                tools: has_tool.then_some(tool).into_iter().collect(),
                tool_choice: choice.clone(),
                response_format: Some(ResponseFormat::JsonObject),
                ..ChatOptions::default()
            };
            let server = FakeTransport::new().reply(text("{\"answer\":5}", is_streamed));
            let answer = run(async {
                let client = lazy(&FakeService::running(), &server).await;
                send(&client, options, is_streamed).await.unwrap()
            });
            let answer: Answer = answer.parse().unwrap().unwrap();
            assert_eq!(answer, Answer { answer: 5 });
            let format = &server.bodies()[0]["response_format"];
            assert_eq!(*format, json!({"type": "json_object"}));
            assert_eq!(count.load(std::sync::atomic::Ordering::SeqCst), 0);
        }
    }
}

#[test]
fn test_foundry_local_required_tools_with_structured_output() {
    let named = json!({"type": "function", "function": {"name": "add"}});
    for (choice, written) in [
        (ToolChoice::REQUIRED, json!("required")),
        (ToolChoice::function("add"), named),
    ] {
        for is_object in BOTH {
            for is_streamed in BOTH {
                let format = if is_object {
                    ResponseFormat::JsonObject
                } else {
                    ResponseFormat::of::<Answer>()
                };
                let options = ChatOptions {
                    tool_choice: Some(choice.clone()),
                    response_format: Some(format),
                    ..ChatOptions::default()
                };
                let replies = [add_call(is_streamed), text("{\"answer\":5}", is_streamed)];
                let (answer, bodies, calls) = ask(&options, replies, is_streamed, true);
                let answer: Answer = answer.unwrap().parse().unwrap().unwrap();
                assert_eq!(answer, Answer { answer: 5 });
                assert_eq!((bodies.len(), calls), (2, 1));
                assert!(bodies[0].get("response_format").is_none());
                assert_eq!(bodies[0]["tool_choice"], written);
                let format = &bodies[1]["response_format"];
                if is_object {
                    assert_eq!(*format, json!({"type": "json_object"}));
                } else {
                    let place = &format["json_schema"]["properties"]["answer"];
                    assert_eq!(place["type"], "integer");
                }
            }
        }
    }
}
