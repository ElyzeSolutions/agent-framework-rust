//! `ChatCompletion/OpenTelemetryChatClientTests.cs`

use agent_framework_core::telemetry::metrics::{TIME_PER_OUTPUT_CHUNK, TIME_TO_FIRST_CHUNK};
use agent_framework_core::telemetry::{Amount, names};
use agent_framework_core::types::{
    ChatResponse, ChatResponseUpdate, Content, Error, ErrorKind, FinishReason, Message, Role,
    UsageDetails,
};
use agent_framework_core::{ChatClient as _, ChatOptions, ClientInfo};
use agent_framework_telemetry::ObservedClient;
use agent_framework_testkit::{FakeClient, Measured, Recorder, Reply, answer, say};
use futures_util::StreamExt as _;
use serde_json::json;

use crate::support::{ask, record, request, said};

fn client(reply: impl Into<Reply>) -> ObservedClient {
    ObservedClient::new(FakeClient::new([reply.into()]).with_info(ClientInfo {
        provider: "testservice".into(),
        model: Some("amazingmodel".to_owned()),
        server_address: Some("http://localhost:12345/something?key=secret".to_owned()),
        ..ClientInfo::default()
    }))
}

fn whale(is_streamed: bool) -> Reply {
    let usage = UsageDetails::new()
        .with(UsageDetails::INPUT, 10)
        .with(UsageDetails::OUTPUT, 20)
        .with(UsageDetails::TOTAL, 42)
        .with(UsageDetails::CACHE_READ, 5)
        .with(UsageDetails::REASONING, 8);
    if !is_streamed {
        let mut answer = ChatResponse {
            response_id: Some("id123".to_owned()),
            finish_reason: Some(FinishReason::STOP),
            usage_details: Some(usage),
            ..say("The blue whale, I think.")
        };
        let properties = &mut answer.additional_properties;
        properties.insert("AndSomethingElse".to_owned(), json!("value2"));
        return answer.into();
    }
    let texts = ["The ", "blue ", "whale,", " ", "", "I", " think."];
    let mut updates: Vec<_> = texts
        .into_iter()
        .map(|text| ChatResponseUpdate {
            response_id: Some("id123".to_owned()),
            ..said(text)
        })
        .collect();
    let mut last = ChatResponseUpdate::new(vec![Content::usage(usage)]);
    last.finish_reason = Some(FinishReason::STOP);
    updates.push(last);
    updates.into()
}

/// The address has no path and no key, and unknown options are never there.
#[tokio::test]
async fn expected_information_logged_async() {
    for (is_sensitive, is_streamed) in [(false, false), (false, true), (true, false), (true, true)]
    {
        let (recording, telemetry) = record(is_sensitive);
        let stop = ["hello", "world", "say \"bye\""];
        let mut options = ChatOptions {
            model: Some("replacementmodel".to_owned()),
            instructions: Some("You are helpful.".into()),
            frequency_penalty: Some(3.0),
            presence_penalty: Some(5.0),
            temperature: Some(6.0),
            top_p: Some(4.0),
            max_tokens: Some(123),
            seed: Some(42),
            stop: Some(stop.map(str::to_owned).to_vec()),
            ..ChatOptions::default()
        };
        let extra = &mut options.additional_properties;
        extra.insert("top_k".to_owned(), json!(7));
        extra.insert("SomethingElse".to_owned(), json!("value2"));
        let question = vec![
            Message::new(Role::SYSTEM, vec!["You are a close friend.".into()]),
            Message::user("What's the biggest animal?"),
        ];
        let request = request(&telemetry, question, options, is_streamed);
        ask(&client(whale(is_streamed)), request).await.unwrap();
        let span = recording.span("chat replacementmodel");
        let get = |name| span.get(name).unwrap();
        assert_eq!(get(names::SERVER_ADDRESS), "localhost");
        assert_eq!(get(names::SERVER_PORT), "12345");
        assert_eq!(get(names::PROVIDER_NAME), "testservice");
        assert_eq!(get(names::REQUEST_MODEL), "replacementmodel");
        let number = |name: &str| span.fields[name].as_f64().unwrap();
        assert!((number(names::FREQUENCY_PENALTY) - 3.0).abs() < 1e-6);
        assert!((number(names::PRESENCE_PENALTY) - 5.0).abs() < 1e-6);
        assert!((number(names::TEMPERATURE) - 6.0).abs() < 1e-6);
        assert!((number(names::TOP_P) - 4.0).abs() < 1e-6);
        assert_eq!(get(names::TOP_K), "7");
        assert_eq!(get(names::MAX_TOKENS), "123");
        assert_eq!(get(names::SEED), "42");
        // .NET writes the two lists as lists since version 11.1. A span of `tracing` has no lists, so they are JSON.
        assert_eq!(span.json(names::STOP_SEQUENCES), Some(json!(stop)));
        assert_eq!(span.get(names::STREAM).is_some(), is_streamed);
        assert_eq!(get(names::RESPONSE_ID), "id123");
        assert_eq!(get(names::FINISH_REASONS), r#"["stop"]"#);
        assert_eq!(get(names::INPUT_TOKENS), "10");
        assert_eq!(get(names::OUTPUT_TOKENS), "20");
        assert_eq!(get(names::CACHE_READ_TOKENS), "5");
        assert_eq!(get(names::REASONING_TOKENS), "8");
        let first = span.fields.get(names::TIME_TO_FIRST_CHUNK);
        assert_eq!(first.is_some(), is_streamed);
        assert!(first.is_none_or(|seconds| seconds.as_f64() >= Some(0.0)));
        let messages = span.json(names::OUTPUT_MESSAGES);
        let whole = json!([{
            "role": "assistant",
            "parts": [{"type": "text", "content": "The blue whale, I think."}],
            "finish_reason": "stop",
        }]);
        assert_eq!(messages, is_sensitive.then_some(whole));
        for name in [names::INPUT_MESSAGES, names::SYSTEM_INSTRUCTIONS] {
            assert_eq!(span.get(name).is_some(), is_sensitive);
        }
        let told = recording.everything();
        assert!(!told.contains("value2") && !told.contains("secret"));
    }
}

/// A hosted file has the general form of Python.
#[tokio::test]
async fn content_parts_serialized_with_modality() {
    for (media_type, modality) in [
        ("image/png", "image"),
        ("audio/wav", "audio"),
        ("video/mp4", "video"),
        ("application/pdf", "application"),
        ("text/plain", "text"),
    ] {
        for is_streamed in [false, true] {
            let contents = vec![
                Content::data([1, 2, 3], media_type),
                Content::uri("https://example.com/content", Some(media_type)).unwrap(),
            ];
            let reply: Reply = if is_streamed {
                vec![agent_framework_testkit::update(contents.clone())].into()
            } else {
                answer(contents.clone()).into()
            };
            let (recording, telemetry) = record(true);
            let question = vec![Message::new(Role::USER, contents)];
            let request = request(&telemetry, question, ChatOptions::default(), is_streamed);
            ask(&client(reply), request).await.unwrap();
            let span = recording.span("chat");
            for name in [names::INPUT_MESSAGES, names::OUTPUT_MESSAGES] {
                let messages = span.json(name).unwrap();
                let common = json!({"mime_type": media_type, "modality": modality});
                let mut blob = common.clone();
                blob["type"] = "blob".into();
                blob["content"] = "AQID".into();
                let mut link = common;
                link["type"] = "uri".into();
                link["uri"] = "https://example.com/content".into();
                assert_eq!(messages[0]["parts"], json!([blob, link]));
            }
        }
    }
}

fn has_place(measured: &Measured) {
    assert!(matches!(measured.amount, Amount::Seconds(seconds) if seconds >= 0.0));
    assert_eq!(measured.get(names::OPERATION), Some("chat"));
    assert_eq!(measured.get(names::REQUEST_MODEL), Some("mymodel"));
    assert_eq!(measured.get(names::RESPONSE_MODEL), Some("responsemodel"));
    assert_eq!(measured.get(names::PROVIDER_NAME), Some("testservice"));
    assert_eq!(measured.get(names::SERVER_ADDRESS), Some("localhost"));
    assert!(measured.names().contains(&names::SERVER_PORT));
}

#[tokio::test]
async fn streaming_chunk_metrics_recorded_for_streaming_calls() {
    let (recording, telemetry) = record(false);
    let mut first = said("First");
    first.model = Some("responsemodel".to_owned());
    let reply = vec![first, said("Second"), said("Third")];
    let options = ChatOptions {
        model: Some("mymodel".to_owned()),
        ..ChatOptions::default()
    };
    let request = request(&telemetry, vec![Message::user("Hello")], options, true);
    ask(&client(reply), request).await.unwrap();
    let to_first = recording.measured(&TIME_TO_FIRST_CHUNK);
    assert_eq!(to_first.len(), 1);
    to_first.iter().for_each(has_place);
    let between = recording.measured(&TIME_PER_OUTPUT_CHUNK);
    assert_eq!(between.len(), 2);
    between.iter().for_each(has_place);
}

#[tokio::test]
async fn streaming_chunk_metrics_not_recorded_for_non_streaming_calls() {
    let (recording, telemetry) = record(false);
    let hello = vec![Message::user("Hello")];
    let request = request(&telemetry, hello, ChatOptions::default(), false);
    ask(&client(say("Response")), request).await.unwrap();
    assert_eq!(recording.measured(&TIME_TO_FIRST_CHUNK).len(), 0);
    assert_eq!(recording.measured(&TIME_PER_OUTPUT_CHUNK).len(), 0);
}

#[tokio::test]
async fn exception_logged_async() {
    for is_streamed in [false, true] {
        let (recording, telemetry) = record(true);
        let error = Error::new(ErrorKind::ChatClient, "test exception message");
        let hello = vec![Message::user("Hello")];
        let request = request(&telemetry, hello, ChatOptions::default(), is_streamed);
        ask(&client(error), request).await.unwrap_err();
        let span = recording.span("chat");
        assert!(span.is_error());
        assert_eq!(span.get(names::ERROR_TYPE).as_deref(), Some("ChatClient"));
        let text = span.get("otel.status_description").unwrap();
        assert!(text.contains("test exception message"));
    }
}

/// Nobody records the span of the request. The span of the reader stays the active one.
#[tokio::test]
async fn streaming_no_listeners_preserves_activity_current() {
    let recording = Recorder::start();
    let telemetry = recording.telemetry(&[("ENABLE_INSTRUMENTATION", "false")]);
    let parent = tracing::info_span!("parent").entered();
    let hello = vec![Message::user("Hello")];
    let request = request(&telemetry.unwrap(), hello, ChatOptions::default(), true);
    let mut stream = client(vec![said("chunk1"), said("chunk2")]).respond(request);
    while let Some(update) = stream.next().await {
        update.unwrap();
        assert_eq!(tracing::Span::current().id(), parent.id());
    }
    stream.finish().await.unwrap();
    assert_eq!(tracing::Span::current().id(), parent.id());
}
