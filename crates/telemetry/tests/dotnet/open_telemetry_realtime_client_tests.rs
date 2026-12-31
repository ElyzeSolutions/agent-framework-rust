//! `Realtime/OpenTelemetryRealtimeClientTests.cs`

use agent_framework_core::Tool;
use agent_framework_core::telemetry::metrics::OPERATION_DURATION;
use agent_framework_core::telemetry::{Telemetry, names};
use agent_framework_core::types::{Content, Result, Role, UsageDetails};
use agent_framework_media::realtime::{
    Answered, AnsweredItem, ClientMessage, Heard, Problem, RealtimeItem, RealtimeOptions,
    RealtimeRequest, RealtimeResponseOptions, ResponseStatus, Said, ServerBody, ServerMessage,
    ServerMessageKind as Kind, SessionKind,
};
use agent_framework_testkit::{Recorder, Recording, SpanRecord, in_time};
use serde_json::{Value, json};

use crate::media::{Fake, broken, call, live};
use crate::support::{read, record};

fn text(kind: Kind, text: &str) -> ServerMessage {
    let said = Said {
        text: Some(text.to_owned()),
        ..Said::default()
    };
    ServerMessage::new(kind, ServerBody::Said(said))
}

fn done(answer: Answered) -> ServerMessage {
    ServerMessage::new(Kind::RESPONSE_DONE, ServerBody::Response(Box::new(answer)))
}

fn heard(text: &str) -> ServerMessage {
    let heard = Heard {
        text: Some(text.to_owned()),
        ..Heard::default()
    };
    ServerMessage::new(
        Kind::INPUT_TRANSCRIPTION_COMPLETED,
        ServerBody::Heard(heard),
    )
}

fn error(text: &str, code: Option<&str>) -> Content {
    let mut error = Content::error(text);
    error.as_error_mut().unwrap().error_code = code.map(str::to_owned);
    error
}

fn with_model() -> RealtimeOptions {
    RealtimeOptions {
        model: Some("test-model".to_owned()),
        ..RealtimeOptions::default()
    }
}

/// Two messages with something in them, and one without.
fn sound() -> Vec<ClientMessage> {
    vec![
        ClientMessage::append_audio(Content::data([1, 2, 3], "audio/pcm")),
        ClientMessage::commit_audio(),
        ClientMessage::respond(RealtimeResponseOptions::default()),
    ]
}

fn item(role: Role, contents: Vec<Content>) -> RealtimeItem {
    RealtimeItem::new(contents).with_role(role)
}

fn result() -> Vec<ClientMessage> {
    let result = Content::function_result("call_1", "result_value");
    vec![
        ClientMessage::add_item(item(Role::TOOL, vec![result])),
        ClientMessage::respond(RealtimeResponseOptions::default()),
    ]
}

fn tool_call() -> ServerMessage {
    let call = Content::function_call("call_123", "search", json!({"query": "test"}).to_string());
    let item = AnsweredItem {
        item: Some(item(Role::ASSISTANT, vec![call])),
        ..AnsweredItem::default()
    };
    ServerMessage::new(Kind::RESPONSE_ITEM_DONE, ServerBody::Item(item))
}

/// Opens a session, sends all of it and reads until the end.
async fn talk(
    telemetry: &Telemetry,
    options: RealtimeOptions,
    sent: Vec<ClientMessage>,
    said: Vec<Result<ServerMessage>>,
) -> Result<()> {
    let request = RealtimeRequest {
        options: Some(options),
        call: call(telemetry),
    };
    let session = live(Fake::new(said)).open(request).await?;
    for message in sent {
        session.send(message).await?;
    }
    in_time(read(session.receive())).await
}

/// The same, where the telemetry may tell private data and the options have only a model.
async fn told(sent: Vec<ClientMessage>, said: Vec<ServerMessage>) -> Vec<SpanRecord> {
    let (recording, telemetry) = record(true);
    let said = said.into_iter().map(Ok).collect();
    talk(&telemetry, with_model(), sent, said).await.unwrap();
    recording.spans()
}

fn input(span: &SpanRecord) -> Value {
    span.json(names::INPUT_MESSAGES).unwrap()
}

fn output(span: &SpanRecord) -> Value {
    span.json(names::OUTPUT_MESSAGES).unwrap()
}

fn search() -> Tool {
    let schema = json!({
        "type": "object",
        "properties": {"query": {"type": "string"}},
        "required": ["query"],
    });
    Tool::declaration("Search", "Search for information.", schema)
}

fn many_tokens() -> UsageDetails {
    UsageDetails::new()
        .with(UsageDetails::INPUT, 15)
        .with(UsageDetails::OUTPUT, 25)
        .with(UsageDetails::TOTAL, 40)
        .with(UsageDetails::CACHE_READ, 3)
        .with(UsageDetails::REASONING, 6)
        .with("prompt/audio_tokens", 10)
        .with("prompt/text_tokens", 5)
        .with("completion/audio_tokens", 18)
        .with("completion/text_tokens", 7)
}

/// The span of an answer starts with its first message. The parts of a text and its end are one message.
#[tokio::test]
async fn expected_information_logged_get_streaming_response_async() {
    for is_sensitive in [false, true] {
        let (recording, telemetry) = record(is_sensitive);
        let options = RealtimeOptions {
            voice: Some("alloy".to_owned()),
            max_output_tokens: Some(500),
            output_modalities: vec!["text".to_owned(), "audio".to_owned()],
            instructions: Some("Be helpful and friendly.".to_owned()),
            tools: Some(vec![search()]),
            ..with_model()
        };
        let created = ServerMessage::new(Kind::RESPONSE_CREATED, ServerBody::Raw);
        let answer = Answered {
            response_id: Some("resp_12345".to_owned()),
            status: Some(ResponseStatus::COMPLETED),
            usage_details: Some(many_tokens()),
            ..Answered::default()
        };
        let said = vec![
            Ok(created),
            Ok(text(Kind::OUTPUT_TEXT_DELTA, "Hello")),
            Ok(text(Kind::OUTPUT_TEXT_DELTA, " there!")),
            Ok(text(Kind::OUTPUT_TEXT_DONE, "Hello there!")),
            Ok(done(answer)),
        ];
        talk(&telemetry, options, sound(), said).await.unwrap();

        let spans = recording.spans();
        assert_eq!(spans.len(), if is_sensitive { 3 } else { 1 });
        let span = spans.last().unwrap();
        assert_eq!(span.name, "realtime test-model");
        for (name, value) in [
            (names::SERVER_ADDRESS, "localhost"),
            (names::SERVER_PORT, "12345"),
            (names::PROVIDER_NAME, "testservice"),
            (names::OPERATION, "chat"),
            (names::REQUEST_MODEL, "test-model"),
            (names::STREAM, "true"),
            (names::MAX_TOKENS, "500"),
            ("gen_ai.realtime.session_kind", "conversation"),
            ("gen_ai.realtime.voice", "alloy"),
            ("gen_ai.realtime.output_modalities", r#"["text","audio"]"#),
            ("gen_ai.realtime.received_modalities", r#"["text"]"#),
            (names::RESPONSE_ID, "resp_12345"),
            (names::FINISH_REASONS, r#"["completed"]"#),
            (names::INPUT_TOKENS, "15"),
            (names::OUTPUT_TOKENS, "25"),
            (names::CACHE_READ_TOKENS, "3"),
            (names::REASONING_TOKENS, "6"),
            ("gen_ai.usage.input_audio_tokens", "10"),
            ("gen_ai.usage.input_text_tokens", "5"),
            ("gen_ai.usage.output_audio_tokens", "18"),
            ("gen_ai.usage.output_text_tokens", "7"),
        ] {
            assert_eq!(span.get(name).as_deref(), Some(value), "{name}");
        }
        let first = span.fields[names::TIME_TO_FIRST_CHUNK].as_f64();
        assert!(first >= Some(0.0));
        // A message of the program is no request, so it is not measured.
        assert_eq!(recording.measured(&OPERATION_DURATION).len(), 1);

        let instructions = json!([{"type": "text", "content": "Be helpful and friendly."}]);
        let instructions = is_sensitive.then_some(instructions);
        assert_eq!(span.json(names::SYSTEM_INSTRUCTIONS), instructions);
        let mut tool = json!({"type": "function", "name": "Search"});
        if is_sensitive {
            tool["description"] = "Search for information.".into();
            tool["parameters"] = search().spec().parameters.as_ref().clone();
            let hello = json!({"type": "text", "content": "Hello there!"});
            let hello = json!([{"role": "assistant", "parts": [hello]}]);
            assert_eq!(output(span), hello);
        }
        assert_eq!(span.json(names::TOOL_DEFINITIONS), Some(json!([tool])));
    }
}

fn is_failed(recording: &Recording, name: &str, text: &str) {
    let span = recording.span("realtime test-model");
    assert!(span.is_error());
    assert_eq!(span.get(names::ERROR_TYPE).as_deref(), Some(name));
    let status = span.get("otel.status_description").unwrap();
    assert!(status.contains(text));
}

/// Also when no answer is open.
#[tokio::test]
async fn get_streaming_response_async_traces_error() {
    let created = ServerMessage::new(Kind::RESPONSE_CREATED, ServerBody::Raw);
    for before in [Some(created), None] {
        let (recording, telemetry) = record(true);
        let error = Err(broken("Streaming error"));
        let said = before.map(Ok).into_iter().chain([error]).collect();
        let end = talk(&telemetry, with_model(), Vec::new(), said).await;
        end.unwrap_err();
        is_failed(&recording, "ChatClient", "Streaming error");
    }
}

#[tokio::test]
async fn get_streaming_response_async_traces_error_from_response() {
    for (code, name) in [
        (Some("internal_error"), "internal_error"),
        (None, "RealtimeError"),
    ] {
        let (recording, telemetry) = record(true);
        let answer = Answered {
            response_id: Some("resp_error".to_owned()),
            status: Some(ResponseStatus::FAILED),
            error: Some(error("Something went wrong", code)),
            ..Answered::default()
        };
        let said = vec![Ok(done(answer))];
        let end = talk(&telemetry, with_model(), Vec::new(), said).await;
        end.unwrap();
        is_failed(&recording, name, "Something went wrong");
    }
}

#[tokio::test]
async fn no_listeners_no_activity_created() {
    let recording = Recorder::start();
    let telemetry = recording.telemetry(&[("ENABLE_INSTRUMENTATION", "false")]);
    let said = vec![Ok(done(Answered::default()))];
    let end = talk(&telemetry.unwrap(), with_model(), sound(), said).await;
    end.unwrap();
    assert_eq!(recording.names().len(), 0);
}

#[tokio::test]
async fn transcription_session_kind_logged() {
    let (recording, telemetry) = record(false);
    let options = RealtimeOptions {
        model: Some("whisper-1".to_owned()),
        kind: SessionKind::TRANSCRIPTION,
        ..RealtimeOptions::default()
    };
    let said = vec![Ok(heard("Hello world")), Ok(done(Answered::default()))];
    talk(&telemetry, options, sound(), said).await.unwrap();
    let span = recording.span("realtime whisper-1");
    let kind = span.get("gen_ai.realtime.session_kind");
    assert_eq!(kind.as_deref(), Some("transcription"));
}

#[tokio::test]
async fn tool_call_content_in_client_messages_logged_as_input_messages() {
    let spans = told(result(), vec![done(Answered::default())]).await;
    assert_eq!(spans.len(), 2);
    let part = json!({"type": "tool_call_response", "id": "call_1", "response": "result_value"});
    let expected = json!([{"role": "tool", "parts": [part]}]);
    assert_eq!(input(&spans[0]), expected);
}

#[tokio::test]
async fn tool_call_content_in_server_messages_logged_as_output_messages() {
    let spans = told(sound(), vec![tool_call(), done(Answered::default())]).await;
    assert_eq!(spans.len(), 3);
    let messages = output(&spans[2]);
    let part = &messages[0]["parts"][0];
    assert_eq!(part["type"], "tool_call");
    assert_eq!(part["id"], "call_123");
    assert_eq!(part["name"], "search");
}

#[tokio::test]
async fn tool_content_not_logged_without_sensitive_data() {
    let (recording, telemetry) = record(false);
    let said = vec![Ok(tool_call()), Ok(done(Answered::default()))];
    let end = talk(&telemetry, with_model(), result(), said).await;
    end.unwrap();
    let span = recording.span("realtime");
    assert_eq!(span.get(names::INPUT_MESSAGES), None);
    assert_eq!(span.get(names::OUTPUT_MESSAGES), None);
    let told = recording.everything();
    assert!(!told.contains("result_value") && !told.contains("query"));
}

#[tokio::test]
async fn audio_buffer_append_message_logged_as_input_message() {
    let spans = told(sound(), vec![done(Answered::default())]).await;
    assert_eq!(spans.len(), 3);
    let part = json!({
        "type": "blob",
        "content": "AQID",
        "mime_type": "audio/pcm",
        "modality": "audio",
    });
    let expected = json!([{"role": "user", "parts": [part]}]);
    assert_eq!(input(&spans[0]), expected);
}

#[tokio::test]
async fn audio_buffer_commit_message_logged_as_input_message() {
    let spans = told(sound(), vec![done(Answered::default())]).await;
    let expected = json!([{"role": "user", "parts": [{"type": "audio_commit"}]}]);
    assert_eq!(input(&spans[1]), expected);
}

#[tokio::test]
async fn response_create_message_with_instructions_logged_as_input_message() {
    let sent = ClientMessage::respond(RealtimeResponseOptions {
        instructions: Some("Be very helpful".to_owned()),
        ..RealtimeResponseOptions::default()
    });
    let spans = told(vec![sent], vec![done(Answered::default())]).await;
    assert_eq!(spans.len(), 2);
    let part = json!({"type": "instructions", "content": "Be very helpful"});
    let expected = json!([{"role": "user", "parts": [part]}]);
    assert_eq!(input(&spans[0]), expected);
}

#[tokio::test]
async fn response_create_message_with_items_logged_as_input_message() {
    let hello = item(Role::USER, vec!["Hello from client".into()]);
    let sent = ClientMessage::respond(RealtimeResponseOptions {
        items: Some(vec![hello]),
        ..RealtimeResponseOptions::default()
    });
    let spans = told(vec![sent], vec![done(Answered::default())]).await;
    assert_eq!(spans.len(), 2);
    let part = json!({"type": "text", "content": "Hello from client"});
    let expected = json!([{"role": "user", "parts": [part]}]);
    assert_eq!(input(&spans[0]), expected);
}

#[tokio::test]
async fn output_text_audio_message_logged_as_output_message() {
    let said = text(Kind::OUTPUT_TEXT_DONE, "Hello from server");
    let spans = told(sound(), vec![said, done(Answered::default())]).await;
    assert_eq!(spans.len(), 3);
    let part = json!({"type": "text", "content": "Hello from server"});
    let expected = json!([{"role": "assistant", "parts": [part]}]);
    assert_eq!(output(&spans[2]), expected);
}

#[tokio::test]
async fn input_audio_transcription_message_logged_as_output_message() {
    let said = vec![
        heard("Transcribed audio content"),
        done(Answered::default()),
    ];
    let spans = told(sound(), said).await;
    assert_eq!(spans.len(), 3);
    let part = json!({"type": "input_transcription", "content": "Transcribed audio content"});
    let expected = json!([{"role": "user", "parts": [part]}]);
    assert_eq!(output(&spans[2]), expected);
}

#[tokio::test]
async fn server_error_message_logged_as_output_message() {
    let problem = Problem {
        error: Some(error("Something went wrong on server", None)),
        ..Problem::default()
    };
    let problem = ServerMessage::new(Kind::ERROR, ServerBody::Problem(problem));
    let spans = told(sound(), vec![problem, done(Answered::default())]).await;
    assert_eq!(spans.len(), 3);
    let part = json!({"type": "error", "content": "Something went wrong on server"});
    let expected = json!([{"role": "system", "parts": [part]}]);
    assert_eq!(output(&spans[2]), expected);
    assert!(!spans[2].is_error());
}

#[tokio::test]
async fn conversation_item_create_with_text_content_logged_as_input_message() {
    let sent = vec![
        ClientMessage::add_item(item(Role::USER, vec!["User text message".into()])),
        ClientMessage::respond(RealtimeResponseOptions::default()),
    ];
    let spans = told(sent, vec![done(Answered::default())]).await;
    assert_eq!(spans.len(), 2);
    let part = json!({"type": "text", "content": "User text message"});
    let expected = json!([{"role": "user", "parts": [part]}]);
    assert_eq!(input(&spans[0]), expected);
}

/// A file of the provider has the general form of Python, as in the span of a chat.
#[tokio::test]
async fn content_parts_in_client_message_logged_with_modality() {
    for (media_type, modality) in [
        ("image/png", "image"),
        ("audio/wav", "audio"),
        ("video/mp4", "video"),
        ("application/pdf", "application"),
        ("application/zip", "application"),
        ("text/plain", "text"),
        ("TEXT/PLAIN; charset=utf-8", "text"),
    ] {
        let contents = vec![
            Content::data([1, 2, 3], media_type),
            Content::uri("https://example.com/content", Some(media_type)).unwrap(),
            Content::hosted_file("file-123"),
        ];
        let sent = vec![ClientMessage::add_item(item(Role::USER, contents))];
        let spans = told(sent, vec![done(Answered::default())]).await;
        assert_eq!(spans.len(), 2);
        let messages = input(&spans[0]);
        let parts = &messages[0]["parts"];
        for place in 0..2 {
            assert_eq!(parts[place]["modality"], modality);
            assert_eq!(parts[place]["mime_type"], media_type);
        }
        assert_eq!(parts[0]["type"], "blob");
        assert_eq!(parts[0]["content"], "AQID");
        assert_eq!(parts[1]["type"], "uri");
        assert_eq!(parts[1]["uri"], "https://example.com/content");
        assert_eq!(parts[2]["type"], "hosted_file");
        assert_eq!(parts[2]["file_id"], "file-123");
    }
}
