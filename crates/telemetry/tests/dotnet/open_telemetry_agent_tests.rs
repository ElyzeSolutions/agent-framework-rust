//! `OpenTelemetryAgentTests.cs`

use agent_framework_core::telemetry::names;
use agent_framework_core::types::{
    AgentResponse, AgentResponseUpdate, Content, Error, FinishReason, Message, Role, UsageDetails,
};
use agent_framework_core::{AgentExt as _, AgentStream, ChatOptions, Delivery, Tool};
use agent_framework_testkit::{Recorder, SpanRecord};
use serde_json::{Value, json};

use crate::small_agent::SmallAgent;
use crate::support::{read, record};

const ANSWER: &str = "The blue whale, I think.";

/// The agent of the tests: one answer, whole or in parts, with its tokens.
fn whale() -> SmallAgent {
    SmallAgent::with(|request| {
        let usage = UsageDetails::new()
            .with(UsageDetails::INPUT, 10)
            .with(UsageDetails::OUTPUT, 20)
            .with(UsageDetails::TOTAL, 42);
        let mut answer = AgentResponse::new(vec![Message::assistant(ANSWER)]);
        answer.response_id = Some("id123".to_owned());
        answer.usage_details = Some(usage);
        answer.finish_reason = Some(FinishReason::STOP);
        let properties = &mut answer.additional_properties;
        properties.insert("system_fingerprint".to_owned(), json!("abcdefgh"));
        if request.delivery == Delivery::Whole {
            return AgentStream::from_response(answer);
        }
        AgentStream::generate(|out| async move {
            for text in ["The ", "blue ", "whale,", " ", "", "I", " think."] {
                out.send(update(text)).await;
            }
            Ok::<_, Error>(answer)
        })
    })
}

fn update(text: &str) -> AgentResponseUpdate {
    AgentResponseUpdate {
        contents: vec![Content::text(text)],
        role: Some(Role::ASSISTANT),
        response_id: Some("id123".to_owned()),
        ..AgentResponseUpdate::default()
    }
}

fn conversation() -> Vec<Message> {
    vec![
        Message::new(Role::SYSTEM, vec!["You are a close friend.".into()]),
        Message::user("Hey!"),
        Message::new(
            Role::ASSISTANT,
            vec![Content::function_call("12345", "GetPersonName", "{}")],
        ),
        Message::new(Role::TOOL, vec![Content::function_result("12345", "John")]),
        Message::assistant("Hey John, what's up?"),
        Message::user("What's the biggest animal?"),
    ]
}

fn text(role: &str, text: &str) -> Value {
    json!({"role": role, "parts": [{"type": "text", "content": text}]})
}

/// The messages of the span with the switch, and no message without it.
fn has_messages(span: &SpanRecord, is_sensitive: bool) {
    if !is_sensitive {
        for name in [
            names::INPUT_MESSAGES,
            names::OUTPUT_MESSAGES,
            names::SYSTEM_INSTRUCTIONS,
        ] {
            assert_eq!(span.get(name), None);
        }
        return;
    }
    let call =
        json!({"type": "tool_call", "id": "12345", "name": "GetPersonName", "arguments": "{}"});
    let result = json!({"type": "tool_call_response", "id": "12345", "response": "John"});
    let expected = json!([
        text("system", "You are a close friend."),
        text("user", "Hey!"),
        {"role": "assistant", "parts": [call]},
        {"role": "tool", "parts": [result]},
        text("assistant", "Hey John, what's up?"),
        text("user", "What's the biggest animal?"),
    ]);
    assert_eq!(span.json(names::INPUT_MESSAGES), Some(expected));
    let answer = json!([text("assistant", ANSWER)]);
    assert_eq!(span.json(names::OUTPUT_MESSAGES), Some(answer));
}

/// The span has no address of a server and no unknown property of the answer, as in Python.
#[tokio::test]
async fn without_chat_options_expected_information_logged_async() {
    for (is_sensitive, is_streamed) in [(false, false), (false, true), (true, false), (true, true)]
    {
        let (recording, telemetry) = record(is_sensitive);
        let agent = whale();
        let run = agent.run(conversation()).value(telemetry);
        if is_streamed {
            read(run.stream()).await.unwrap();
        } else {
            run.await.unwrap();
        }
        let span = recording.span("invoke_agent test_agent");
        let get = |name| span.get(name).unwrap();
        assert_eq!(get(names::OPERATION), "invoke_agent");
        assert_eq!(get(names::PROVIDER_NAME), "test_agent_system");
        assert_eq!(get(names::AGENT_NAME), "test_agent");
        assert_eq!(get(names::AGENT_ID), "test_agent_id");
        assert_eq!(get(names::AGENT_DESCRIPTION), "Test agent description");
        assert_eq!(get(names::REQUEST_MODEL), "TestModel");
        assert_eq!(get(names::RESPONSE_ID), "id123");
        assert_eq!(get(names::INPUT_TOKENS), "10");
        assert_eq!(get(names::OUTPUT_TOKENS), "20");
        has_messages(&span, is_sensitive);
        assert_eq!(span.get(names::SYSTEM_INSTRUCTIONS), None);
        assert_eq!(span.get(names::TOOL_DEFINITIONS), None);
        assert_eq!(span.get(names::SERVER_ADDRESS), None);
        assert!(!recording.everything().contains("abcdefgh"));
    }
}

fn options() -> ChatOptions {
    let schema = json!({"type": "object", "properties": {"personName": {"type": "string"}}});
    let text = "Gets the age of a person by name.";
    let run = |_: agent_framework_core::types::JsonMap, _| std::future::ready("7");
    let mut options = ChatOptions {
        model: Some("replacementmodel".to_owned()),
        instructions: Some("You are helpful.".into()),
        frequency_penalty: Some(3.0),
        presence_penalty: Some(5.0),
        temperature: Some(6.0),
        top_p: Some(4.0),
        max_tokens: Some(123),
        seed: Some(42),
        stop: Some(vec!["hello".to_owned(), "world".to_owned()]),
        tools: vec![Tool::with_schema("GetPersonAge", text, schema, run)],
        ..ChatOptions::default()
    };
    let extra = &mut options.additional_properties;
    extra.insert("top_k".to_owned(), json!(7));
    extra.insert("SomethingElse".to_owned(), json!("value2"));
    options
}

#[tokio::test]
async fn with_chat_options_expected_information_logged_async() {
    for (is_sensitive, is_streamed) in [(false, false), (false, true), (true, false), (true, true)]
    {
        let (recording, telemetry) = record(is_sensitive);
        let agent = whale();
        let run = agent
            .run(conversation())
            .options(options())
            .value(telemetry);
        if is_streamed {
            read(run.stream()).await.unwrap();
        } else {
            run.await.unwrap();
        }
        let span = recording.span("invoke_agent test_agent");
        let number = |name: &str| span.fields[name].as_f64().unwrap();
        assert!((number(names::FREQUENCY_PENALTY) - 3.0).abs() < 1e-6);
        assert!((number(names::PRESENCE_PENALTY) - 5.0).abs() < 1e-6);
        assert!((number(names::TEMPERATURE) - 6.0).abs() < 1e-6);
        assert!((number(names::TOP_P) - 4.0).abs() < 1e-6);
        let get = |name| span.get(name).unwrap();
        assert_eq!(get(names::REQUEST_MODEL), "replacementmodel");
        assert_eq!(get(names::TOP_K), "7");
        assert_eq!(get(names::MAX_TOKENS), "123");
        assert_eq!(get(names::SEED), "42");
        assert_eq!(
            span.json(names::STOP_SEQUENCES),
            Some(json!(["hello", "world"]))
        );
        let tools = span.json(names::TOOL_DEFINITIONS).unwrap();
        assert_eq!(tools[0]["name"], "GetPersonAge");
        assert_eq!(tools[0]["parameters"]["type"], "object");
        let instructions = json!([{"type": "text", "content": "You are helpful."}]);
        let told = span.json(names::SYSTEM_INSTRUCTIONS);
        assert_eq!(told, is_sensitive.then_some(instructions));
        assert!(!recording.everything().contains("SomethingElse"));
        assert!(!recording.everything().contains("value2"));
    }
    // Nobody listens.
    let recording = Recorder::start();
    let telemetry = recording.telemetry(&[("ENABLE_INSTRUMENTATION", "false")]);
    let agent = whale();
    let run = agent.run(conversation()).options(options());
    run.value(telemetry.unwrap()).await.unwrap();
    assert_eq!(recording.names(), <[&str; 0]>::default());
}

#[tokio::test]
async fn run_streaming_async_reports_response_model_from_inner_update_async() {
    let (recording, telemetry) = record(false);
    let agent = SmallAgent::with(|_| {
        AgentStream::generate(|out| async move {
            let update = AgentResponseUpdate {
                model: Some("innermodel".to_owned()),
                ..update("ok")
            };
            let mut all = agent_framework_core::types::AgentResponseJoiner::new();
            all.push(update.clone())?;
            out.send(update).await;
            all.finish()
        })
    });
    read(agent.run("hi").value(telemetry).stream())
        .await
        .unwrap();
    let span = recording.span("invoke_agent");
    let model = span.get(names::RESPONSE_MODEL);
    assert_eq!(model.as_deref(), Some("innermodel"));
}
