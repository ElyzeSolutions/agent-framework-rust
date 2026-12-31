//! Live sessions: the connection, its options, and what goes wrong.

use std::sync::Arc;

use agent_framework_core::types::{Content, Error, ErrorKind};
use agent_framework_core::{StopToken, Tool, ToolRunner};
use agent_framework_media::realtime::{
    AudioFormat, ClientMessage, RealtimeClient as _, RealtimeItem, RealtimeOptions,
    RealtimeRequest, RealtimeResponseOptions, RealtimeSession, ServerMessage, ServerMessageKind,
    SessionKind, TranscriptionOptions,
};
use agent_framework_testkit::{FakeSocket, FakeTransport, HttpReply};
use agent_framework_transport::TransportErrorKind;
use futures_util::{StreamExt as _, TryStreamExt as _};
use http::StatusCode;
use serde_json::{Value, json};

use crate::media::live;
use crate::requests::{map, run};

fn service(socket: &FakeSocket) -> FakeTransport {
    FakeTransport::new().reply(HttpReply::Socket(socket.clone()))
}

async fn open(socket: &FakeSocket, options: RealtimeOptions) -> Arc<dyn RealtimeSession> {
    let client = live(&service(socket));
    client.open(RealtimeRequest::new(options)).await.unwrap()
}

async fn all(session: &dyn RealtimeSession) -> Vec<ServerMessage> {
    session.receive().try_collect().await.unwrap()
}

#[test]
fn the_address_names_the_model_and_no_header_gets_into_the_options() {
    let socket = FakeSocket::new();
    let service = service(&socket);
    let options = RealtimeOptions {
        instructions: Some("Be short.".into()),
        extra: map(json!({"extra_headers": {"x-team": "a"}, "timeout": 5})),
        ..RealtimeOptions::default()
    };
    run(live(&service).open(RealtimeRequest::new(options))).unwrap();
    let sent = &service.sent()[0];
    assert_eq!(sent.path, "realtime?model=gpt-realtime");
    assert_eq!(sent.headers["x-team"], "a");
    let update = json!({
        "type": "session.update",
        "session": {"type": "realtime", "instructions": "Be short."},
    });
    assert_eq!(socket.sent(), [update]);
}

#[test]
fn a_session_without_options_sends_nothing() {
    let socket = FakeSocket::new();
    let session = run(live(&service(&socket)).open(RealtimeRequest::default())).unwrap();
    assert_eq!(socket.sent().len(), 0);
    assert!(session.options().is_none());
}

#[test]
fn a_session_that_only_writes_down_has_its_model_in_the_options() {
    let socket = FakeSocket::new();
    let service = service(&socket);
    let options = RealtimeOptions {
        kind: SessionKind::TRANSCRIPTION,
        input_format: Some(AudioFormat::new("audio/pcm", 24_000)),
        transcription: Some(TranscriptionOptions {
            model: Some("gpt-4o-transcribe".into()),
            language: Some("de".into()),
            prompt: None,
        }),
        ..RealtimeOptions::default()
    };
    run(live(&service).open(RealtimeRequest::new(options))).unwrap();
    assert_eq!(service.paths(), ["GET realtime?intent=transcription"]);
    let session = json!({"type": "transcription", "audio": {"input": {
        "format": {"type": "audio/pcm", "rate": 24_000},
        "transcription": {"model": "gpt-4o-transcribe", "language": "de"},
    }}});
    assert_eq!(socket.sent()[0]["session"], session);
}

#[test]
fn the_service_confirms_the_options_and_the_tools_stay() {
    let confirmed = json!({"type": "session.updated", "session": {
        "type": "realtime", "model": "gpt-realtime-2", "instructions": "Be short.",
        "audio": {"output": {"voice": "marin", "format": {"type": "audio/pcmu"}}},
        "output_modalities": ["audio"], "max_output_tokens": "inf", "tools": [{"name": "now"}],
    }});
    let sound = json!({"type": "response.output_audio.delta", "delta": "AQID"});
    let socket = FakeSocket::new().saying(&[confirmed, sound]);
    socket.end();
    run(async {
        let options = RealtimeOptions {
            tools: Some(vec![Tool::declaration("now", "", json!({}))]),
            ..RealtimeOptions::default()
        };
        let session = open(&socket, options).await;
        assert_eq!(session.options().unwrap().voice, None);
        let messages = all(session.as_ref()).await;
        let options = session.options().unwrap();
        assert_eq!(options.voice.as_deref(), Some("marin"));
        assert_eq!(options.model.as_deref(), Some("gpt-realtime-2"));
        assert_eq!(options.max_output_tokens, None);
        assert_eq!(
            options.output_format,
            Some(AudioFormat::new("audio/pcmu", 8_000))
        );
        let tool = &options.tools.as_ref().unwrap()[0];
        assert!(matches!(tool.runner(), ToolRunner::Host));
        // The sound has the format that the service confirmed.
        let text = format!("{:?}", messages[1].body);
        assert!(text.contains("audio/pcmu"), "{text}");
    });
}

#[test]
fn a_refused_connection_says_why() {
    let refusal = json!({"error": {"message": "Wrong key", "code": "invalid_api_key"}});
    let service = FakeTransport::new().otherwise(HttpReply::status(
        StatusCode::UNAUTHORIZED,
        refusal.to_string(),
    ));
    let error = failed(run(live(&service).open(RealtimeRequest::default())));
    assert_eq!(error.kind(), ErrorKind::IntegrationInvalidAuth);
    assert!(error.to_string().contains("Wrong key"), "{error}");
}

fn failed(opened: Result<Arc<dyn RealtimeSession>, Error>) -> Error {
    match opened {
        Ok(_) => panic!("the session is open"),
        Err(error) => error,
    }
}

#[test]
fn a_connection_that_breaks_gives_its_messages_and_then_an_error() {
    let socket = FakeSocket::new().saying(&[json!({"type": "response.created"})]);
    socket.fail(TransportErrorKind::Interrupted);
    let seen = run(async {
        let client = live(&service(&socket));
        let session = client.open(RealtimeRequest::default()).await.unwrap();
        session.receive().collect::<Vec<_>>().await
    });
    assert_eq!(seen.len(), 2);
    assert!(seen[0].is_ok() && seen[1].is_err(), "{seen:?}");
}

#[test]
fn a_message_that_is_no_json_is_an_error_without_its_text() {
    let socket = FakeSocket::new();
    socket.say_text("{\"secret\": ");
    let error = run(async {
        let session = open(&socket, RealtimeOptions::default()).await;
        session.receive().try_next().await.unwrap_err()
    });
    assert!(!format!("{error:?}").contains("secret"), "{error:?}");
}

#[test]
fn only_one_reads_and_the_next_reader_goes_on() {
    let events =
        ["a", "b", "c"].map(|text| json!({"type": "response.output_text.delta", "delta": text}));
    let socket = FakeSocket::new().saying(&events);
    socket.end();
    run(async {
        let session = open(&socket, RealtimeOptions::default()).await;
        let mut first = session.receive();
        first.try_next().await.unwrap().unwrap();
        let error = session.receive().try_next().await.unwrap_err();
        assert!(error.to_string().contains("reads this live session"));
        drop(first);
        let rest = all(session.as_ref()).await;
        assert_eq!(rest.len(), 2, "{rest:?}");
        assert_eq!(all(session.as_ref()).await.len(), 0);
    });
}

#[test]
fn a_program_can_send_while_it_reads() {
    let socket = FakeSocket::new().answering(|event| match event["type"].as_str() {
        Some("response.create") => vec![json!({"type": "response.created"})],
        _ => Vec::new(),
    });
    run(async {
        let session = open(&socket, RealtimeOptions::default()).await;
        let mut messages = session.receive();
        let read = messages.try_next();
        let sent = session.send(ClientMessage::respond(RealtimeResponseOptions::default()));
        let (message, sent) = tokio::join!(read, sent);
        sent.unwrap();
        let message = message.unwrap().unwrap();
        assert_eq!(message.kind, ServerMessageKind::RESPONSE_CREATED);
    });
}

#[test]
fn the_stop_of_the_run_ends_the_reader_and_the_writer() {
    let socket = FakeSocket::new();
    let error = run(async {
        let stop = StopToken::new();
        let mut request = RealtimeRequest::default();
        request.call.stop = stop.clone();
        let session = live(&service(&socket)).open(request).await.unwrap();
        let mut messages = session.receive();
        let (read, ()) = tokio::join!(messages.try_next(), async {
            stop.stop("the person left");
        });
        let item = RealtimeItem::new(vec![Content::text("Hi")]);
        let sent = session.send(ClientMessage::add_item(item)).await;
        assert_eq!(sent.unwrap_err().kind(), ErrorKind::Cancelled);
        read.unwrap_err()
    });
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert_eq!(socket.sent(), Vec::<Value>::new());
}

#[test]
fn a_closed_session_ends_its_stream_without_an_error() {
    let socket = FakeSocket::new();
    run(async {
        let session = open(&socket, RealtimeOptions::default()).await;
        session.close().await.unwrap();
        session.close().await.unwrap();
        assert_eq!(all(session.as_ref()).await.len(), 0);
        let late = session.send(ClientMessage::commit_audio()).await;
        late.unwrap_err();
    });
    assert!(socket.is_closed());
}
