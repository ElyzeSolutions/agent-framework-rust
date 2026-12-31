//! What the client refuses, and what it sends.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use agent_framework_agent::ChatAgent;
use agent_framework_core::types::{
    Content, ContentKind, ErrorKind, FunctionResult, JsonMap, Message, ReasoningContent, Role,
};
use agent_framework_core::{
    AgentExt as _, ChatClient as _, ChatOptions, ChatRequest, Instructions, ResponseFormat, Tool,
    ToolChoice,
};
use agent_framework_testkit::FakeTransport;
use agent_framework_typesafe::{Question, Questions, TypeSafeChatClient, state};
use serde_json::{Value, json};

use crate::service::{
    ask, asking, client_of, hello, noul, questions, reply, request, run, send, usual_reply,
};

fn refused(options: ChatOptions, text: &str) {
    let error = ask(options).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    assert!(error.message().contains(text), "{error}");
}

fn image(address: &str) -> Content {
    Content::uri(address, Some("image/png")).unwrap()
}

fn object(value: Value) -> JsonMap {
    serde_json::from_value(value).unwrap()
}

#[test]
fn test_streaming_is_rejected_on_consumption() {
    let server = FakeTransport::new();
    let stream = client_of(&server).respond(ChatRequest::new(hello(), asking()));
    let error = run(stream.finish()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    assert!(error.message().contains("streaming"));
    assert!(server.sent().is_empty());
}

#[test]
fn test_streaming_approval_resume_is_rejected_before_execution() {
    let count = Arc::new(AtomicU32::new(0));
    let seen = Arc::clone(&count);
    let guarded = Tool::with_schema("guarded", "", json!({}), move |_: JsonMap, _| {
        seen.fetch_add(1, Ordering::Relaxed);
        async { "done" }
    });
    let call = json!({"type": "choice", "choice": "t0", "confidence": 1.0, "probabilities": {}});
    let server = FakeTransport::new().reply(reply(json!({
        "urgent": noul(0.1), "__af_tool__.route": call,
    })));
    let agent = ChatAgent::builder(client_of(&server)).tools(guarded.needs_approval());
    let agent = agent.options(&asking()).build().unwrap();
    let session = agent_framework_core::Session::new();
    let error = run(async {
        let paused = agent.run("go").session(&session).await.unwrap();
        let contents = paused.messages.iter().flat_map(|message| &message.contents);
        let mut asked = contents.filter(|content| content.user_input_request);
        let asked = asked.next().expect("a question for a person");
        let yes = asked.to_approval_response(true).unwrap();
        let yes = Message::new(Role::USER, vec![yes]);
        let resumed = agent.run(yes).session(&session).stream();
        resumed.finish().await.unwrap_err()
    });
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    assert!(error.message().contains("streaming"));
    assert_eq!(count.load(Ordering::Relaxed), 0);
}

/// Names that are not a text cannot be written in Rust.
#[test]
fn test_invalid_options_are_rejected() {
    refused(ChatOptions::default(), "non-empty list of Questions");
    for format in [
        Questions::new().into(),
        ResponseFormat::JsonObject,
        ResponseFormat::schema("answer", json!({"type": "object"})),
        ResponseFormat::Other(object(json!({"urgent": "Is this urgent?"}))),
    ] {
        let options = ChatOptions {
            response_format: Some(format),
            ..ChatOptions::default()
        };
        refused(options, "non-empty list of Questions");
    }
    let extra = object(json!({"questions": questions().to_json()}));
    refused(ChatOptions { extra, ..asking() }, "questions");
    let temperature = Some(0.2);
    refused(
        ChatOptions {
            temperature,
            ..asking()
        },
        "temperature",
    );
    let tools = vec![Tool::service(object(json!({"type": "web_search"})))];
    refused(ChatOptions { tools, ..asking() }, "only functions");
    let tool_choice = Some(ToolChoice::REQUIRED);
    refused(
        ChatOptions {
            tool_choice,
            ..asking()
        },
        "no tools",
    );
    let allow_multiple_tool_calls = Some(true);
    refused(
        ChatOptions {
            allow_multiple_tool_calls,
            ..asking()
        },
        "one tool call",
    );
}

#[test]
fn test_non_text_content_is_rejected() {
    let image = image("https://example.com/image.png");
    let message = Message::new(Role::USER, vec![image]);
    let error = send(&client_of(&FakeTransport::new()), vec![message], asking()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    assert!(
        error
            .message()
            .contains("only supports text, reasoning summaries")
    );
}

#[test]
fn test_reasoning_summary_is_serialized_without_protected_data() {
    let mut reasoning = Content::reasoning("Public reasoning summary");
    if let ContentKind::Reasoning(ReasoningContent { protected_data, .. }) = &mut reasoning.kind {
        *protected_data = Some("opaque-provider-data".into());
    }
    let message = Message::new(Role::ASSISTANT, vec![reasoning]);
    let state = state(&request(vec![message], ChatOptions::default())).unwrap();
    let contents = json!([{"type": "text_reasoning", "text": "Public reasoning summary"}]);
    assert_eq!(
        state,
        json!({"messages": [{"role": "assistant", "contents": contents}]})
    );
}

#[test]
fn test_empty_text_messages_are_rejected() {
    let client = client_of(&FakeTransport::new());
    let error = send(&client, vec![Message::user("")], asking()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    assert!(error.message().contains("non-empty text message"));
}

fn result(items: Vec<Content>, text: &str) -> Message {
    let result = FunctionResult {
        call_id: "call-1".to_owned(),
        result: Some(text.into()),
        items: Some(items).filter(|items| !items.is_empty()),
        ..FunctionResult::default()
    };
    let content = Content::new(ContentKind::FunctionResult(result));
    Message::new(Role::TOOL, vec![content])
}

#[test]
fn test_rich_function_result_content_is_rejected() {
    let chart = image("https://example.com/chart.png");
    let messages = vec![Message::user("show a chart"), result(vec![chart], "")];
    let error = send(&client_of(&FakeTransport::new()), messages, asking()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClientInvalidRequest);
    assert!(error.message().contains("text items only"));
}

#[test]
fn test_text_function_result_items_are_serialized() {
    let items = vec![Content::text("first"), Content::text("second")];
    let messages = vec![Message::user("run"), result(items, "first\nsecond")];
    let state = state(&request(messages, ChatOptions::default())).unwrap();
    let expected = json!({
        "type": "function_result",
        "call_id": "call-1",
        "result": "first\nsecond",
        "items": [{"type": "text", "text": "first"}, {"type": "text", "text": "second"}],
    });
    assert_eq!(state["messages"][1]["contents"][0], expected);
}

#[test]
fn test_simple_mcp_result_wrapper_is_unwrapped() {
    let server = FakeTransport::new().reply(usual_reply());
    let messages = vec![result(Vec::new(), r#"{"result": "Paris is sunny."}"#)];
    let answer = send(&client_of(&server), messages, asking()).unwrap();
    assert_eq!(answer.text(), "Paris is sunny.");
}

/// Rust has one place for open options.
#[test]
fn test_client_kwargs_are_rejected() {
    let extra = object(json!({"unsupported": true}));
    refused(ChatOptions { extra, ..asking() }, "unsupported");
}

/// A model that is not a text cannot be written in Rust.
#[test]
fn test_invalid_common_option_types_are_rejected() {
    let instructions = Some(Instructions::Parts(vec!["invalid".into()]));
    let options = ChatOptions {
        instructions,
        ..asking()
    };
    refused(options, "instructions must be a string");
}

/// The model comes from the request, the client or the usual one.
#[test]
fn test_request_and_response_mapping() {
    let server = FakeTransport::new().reply(usual_reply());
    let client = TypeSafeChatClient::builder().transport(server.clone());
    let client = client.model("jev-latest").build().unwrap();
    let messages = vec![
        Message::user("first"),
        Message::new(Role::ASSISTANT, vec![Content::text("second")]),
    ];
    let options = ChatOptions {
        instructions: Some("Evaluate the conversation.".into()),
        model: Some("jev-preview".to_owned()),
        ..asking()
    };
    let answer = send(&client, messages, options).unwrap();
    let expected = json!({
        "state": {
            "messages": [
                {"role": "user", "contents": [{"type": "text", "text": "first"}]},
                {"role": "assistant", "contents": [{"type": "text", "text": "second"}]},
            ],
            "instructions": "Evaluate the conversation.",
        },
        "questions": {"urgent": {"type": "noul", "instructions": "Is this urgent?"}},
        "model": "jev-preview",
    });
    assert_eq!(server.bodies(), [expected]);
    super::answers::check_usual(&answer);
}

#[test]
fn test_questions_response_format_forces_system_one_response_model() {
    let answer = ask(asking()).unwrap();
    super::answers::check_usual(&answer);
}

#[test]
fn test_default_questions_support_framework_calls_without_response_format() {
    let server = FakeTransport::new().reply(usual_reply());
    let client = TypeSafeChatClient::builder().transport(server.clone());
    let client = client.default_questions(questions()).build().unwrap();
    let options = ChatOptions {
        tool_choice: Some(ToolChoice::NONE),
        ..ChatOptions::default()
    };
    let answer = send(&client, vec![Message::user("Classify this.")], options).unwrap();
    super::answers::check_usual(&answer);
    let expected = Value::from(questions().to_json());
    assert_eq!(server.bodies()[0]["questions"], expected);
}

#[test]
fn test_direct_mcp_tool_requires_agent_expansion() {
    let server = object(json!({"type": "mcp", "server_url": "https://example.com/mcp"}));
    let tools = vec![Tool::service(server)];
    refused(
        ChatOptions { tools, ..asking() },
        "Pass an MCP server to an agent",
    );
}

#[test]
fn test_required_unsupported_tool_schema_is_rejected() {
    let query = json!({"query": {"type": "string"}});
    let schema = json!({"type": "object", "properties": query, "required": ["query"]});
    let options = ChatOptions {
        tools: vec![Tool::declaration(
            "search",
            "Search arbitrary text.",
            schema,
        )],
        tool_choice: Some(ToolChoice::REQUIRED),
        ..asking()
    };
    refused(options, "no supported tools remain");
}

/// In Rust a model is always a text. A question with a wrong form is the mistake that a program can still make, and it comes first too.
#[test]
fn test_invalid_model_is_rejected_before_tool_compilation() {
    let empty = Question::choice(Vec::<(String, Value)>::new());
    let options = ChatOptions {
        response_format: Some(Questions::new().with("city", empty).into()),
        tools: vec![Tool::declaration("x", "", json!({"type": "string"}))],
        tool_choice: Some(ToolChoice::REQUIRED),
        ..ChatOptions::default()
    };
    refused(options, "at least one choice is required");
}
