//! Live sessions: each message of the program and each event of the service.

use agent_framework_core::types::Role;
use agent_framework_core::types::{Content, ContentKind, UsageDetails};
use agent_framework_core::{Tool, ToolChoice};
use agent_framework_media::realtime::{
    AudioFormat, ClientMessage, RealtimeClient as _, RealtimeItem, RealtimeOptions,
    RealtimeRequest, RealtimeResponseOptions, ResponseStatus, ServerBody, ServerMessage,
    ServerMessageKind as Kind, VoiceDetection,
};
use agent_framework_testkit::{FakeSocket, FakeTransport, HttpReply};
use futures_util::{StreamExt as _, TryStreamExt as _};
use serde_json::{Value, json};

use crate::media::live;
use crate::requests::{map, run};

/// What the service gets for these messages, or the error of the first one that cannot be sent.
fn send(messages: Vec<ClientMessage>) -> Result<Vec<Value>, String> {
    let socket = FakeSocket::new();
    let service = FakeTransport::new().reply(HttpReply::Socket(socket.clone()));
    run(async {
        let session = live(&service).open(RealtimeRequest::default()).await;
        let session = session.unwrap();
        for message in messages {
            let sent = session.send(message).await;
            sent.map_err(|error| error.to_string())?;
        }
        Ok(socket.sent())
    })
}

fn sent(message: ClientMessage) -> Value {
    send(vec![message]).unwrap().remove(0)
}

fn refused(contents: Vec<Content>) -> String {
    let message = ClientMessage::add_item(RealtimeItem::new(contents));
    send(vec![message]).unwrap_err()
}

/// The message that a program gets for this event.
fn read(event: &Value) -> ServerMessage {
    let socket = FakeSocket::new().saying(std::slice::from_ref(event));
    let service = FakeTransport::new().reply(HttpReply::Socket(socket));
    run(async {
        let session = live(&service).open(RealtimeRequest::default()).await;
        let message = session.unwrap().receive().try_next().await;
        message.unwrap().unwrap()
    })
}

/// The messages of one session for these events.
fn read_all(events: &[Value]) -> Vec<ServerMessage> {
    let socket = FakeSocket::new().saying(events);
    let service = FakeTransport::new().reply(HttpReply::Socket(socket));
    run(async {
        let session = live(&service).open(RealtimeRequest::default()).await;
        let messages = session.unwrap().receive().take(events.len());
        messages.try_collect().await.unwrap()
    })
}

fn pcm() -> Content {
    Content::uri("data:audio/pcm;base64,AQID", None).unwrap()
}

#[test]
fn the_options_of_a_session_have_their_place() {
    let options = RealtimeOptions {
        model: Some("gpt-realtime-2".into()),
        input_format: Some(AudioFormat::new("audio/pcma", 8_000)),
        output_format: Some(AudioFormat::new("audio/pcm", 24_000)),
        voice: Some("marin".into()),
        voice_detection: Some(VoiceDetection {
            is_enabled: true,
            allows_interruption: false,
        }),
        output_modalities: vec!["audio".into()],
        max_output_tokens: Some(100),
        tool_choice: Some(ToolChoice::REQUIRED),
        tools: Some(vec![Tool::declaration(
            "now",
            "The time",
            json!({"type": "object"}),
        )]),
        extra: map(json!({
            "audio": {"output": {"speed": 1.5}, "input": {"noise_reduction": {"type": "near_field"}}},
            "tracing": "auto",
        })),
        ..RealtimeOptions::default()
    };
    let session = json!({
        "type": "realtime", "model": "gpt-realtime-2",
        "audio": {
            "input": {
                "format": {"type": "audio/pcma"},
                "turn_detection": {
                    "type": "server_vad", "create_response": true, "interrupt_response": false,
                },
                "noise_reduction": {"type": "near_field"},
            },
            "output": {
                "format": {"type": "audio/pcm", "rate": 24_000}, "voice": "marin", "speed": 1.5,
            },
        },
        "output_modalities": ["audio"], "max_output_tokens": 100, "tool_choice": "required",
        "tools": [{
            "type": "function", "name": "now", "description": "The time",
            "parameters": {"type": "object"},
        }],
        "tracing": "auto",
    });
    let event = sent(ClientMessage::update_session(options));
    assert_eq!(event, json!({"type": "session.update", "session": session}));
}

#[test]
fn a_program_can_turn_the_detection_off_and_take_the_tools_away() {
    let options = RealtimeOptions {
        voice_detection: Some(VoiceDetection {
            is_enabled: false,
            allows_interruption: false,
        }),
        tools: Some(Vec::new()),
        ..RealtimeOptions::default()
    };
    let event = sent(ClientMessage::update_session(options));
    let session = json!({
        "type": "realtime", "tools": [], "audio": {"input": {"turn_detection": null}},
    });
    assert_eq!(event["session"], session);
}

#[test]
fn each_item_has_its_own_form() {
    let items = [
        (
            RealtimeItem::new(vec![Content::text("Hi"), pcm()]).with_id("i1"),
            json!({"type": "message", "id": "i1", "role": "user", "content": [
                {"type": "input_text", "text": "Hi"}, {"type": "input_audio", "audio": "AQID"},
            ]}),
        ),
        (
            RealtimeItem::new(vec![Content::text("Hello")]).with_role(Role::ASSISTANT),
            json!({"type": "message", "role": "assistant", "content": [
                {"type": "output_text", "text": "Hello"},
            ]}),
        ),
        (
            RealtimeItem::new(vec![
                Content::uri("https://example.com/a.png", Some("image/png")).unwrap(),
            ]),
            json!({"type": "message", "role": "user", "content": [
                {"type": "input_image", "image_url": "https://example.com/a.png"},
            ]}),
        ),
        (
            RealtimeItem::new(vec![Content::function_result("c1", json!("12:00"))]),
            json!({"type": "function_call_output", "call_id": "c1", "output": "12:00"}),
        ),
        (
            RealtimeItem::new(vec![Content::function_call("c1", "now", "{}")]),
            json!({"type": "function_call", "call_id": "c1", "name": "now", "arguments": "{}"}),
        ),
    ];
    for (item, expected) in items {
        let event = sent(ClientMessage::add_item(item));
        let expected = json!({"type": "conversation.item.create", "item": expected});
        assert_eq!(event, expected);
    }
}

#[test]
fn an_item_that_the_service_cannot_take_is_an_error() {
    refused(Vec::new());
    let mixed = refused(vec![
        Content::text("Hi"),
        Content::function_result("c1", json!("1")),
    ]);
    assert!(mixed.contains("function_result"), "{mixed}");
    let address = Content::uri("https://example.com/a.wav", Some("audio/wav")).unwrap();
    assert!(refused(vec![address]).contains("bytes"));
    let image = Content::uri("data:image/png;base64,AQID", None).unwrap();
    send(vec![ClientMessage::append_audio(image)]).unwrap_err();
}

#[test]
fn sound_and_open_events_go_out_with_their_id() {
    let events = send(vec![
        ClientMessage::append_audio(pcm()).with_id("e1"),
        ClientMessage::commit_audio(),
        ClientMessage::raw(map(json!({"type": "response.cancel"}))).with_id("e2"),
        ClientMessage::respond(RealtimeResponseOptions::default()),
    ]);
    let expected = [
        json!({"type": "input_audio_buffer.append", "audio": "AQID", "event_id": "e1"}),
        json!({"type": "input_audio_buffer.commit"}),
        json!({"type": "response.cancel", "event_id": "e2"}),
        json!({"type": "response.create"}),
    ];
    assert_eq!(events.unwrap(), expected);
}

#[test]
fn an_answer_can_have_its_own_options() {
    let options = RealtimeResponseOptions {
        items: Some(vec![RealtimeItem::new(vec![Content::text("Hi")])]),
        is_outside_conversation: Some(true),
        voice: Some("cedar".into()),
        metadata: map(json!({"turn": 3, "topic": "time"})),
        ..RealtimeResponseOptions::default()
    };
    let response = json!({
        "audio": {"output": {"voice": "cedar"}},
        "conversation": "none",
        "input": [{"type": "message", "role": "user", "content": [
            {"type": "input_text", "text": "Hi"},
        ]}],
        "metadata": {"turn": "3", "topic": "time"},
    });
    assert_eq!(sent(ClientMessage::respond(options))["response"], response);
}

#[test]
fn text_and_sound_of_the_model_have_their_place() {
    let place = json!({
        "event_id": "e", "response_id": "r", "item_id": "i", "output_index": 1, "content_index": 2,
    });
    let cases = [
        (
            "response.output_text.delta",
            "delta",
            Kind::OUTPUT_TEXT_DELTA,
        ),
        ("response.text.delta", "delta", Kind::OUTPUT_TEXT_DELTA),
        ("response.output_text.done", "text", Kind::OUTPUT_TEXT_DONE),
        (
            "response.output_audio_transcript.delta",
            "delta",
            Kind::OUTPUT_TRANSCRIPTION_DELTA,
        ),
        (
            "response.audio_transcript.done",
            "transcript",
            Kind::OUTPUT_TRANSCRIPTION_DONE,
        ),
    ];
    for (name, field, kind) in cases {
        let mut event = place.clone();
        event["type"] = name.into();
        event[field] = " Hi".into();
        let message = read(&event);
        assert_eq!((message.kind, message.id.as_deref()), (kind, Some("e")));
        let ServerBody::Said(said) = message.body else {
            panic!("{name}");
        };
        assert_eq!(said.text.as_deref(), Some(" Hi"));
        assert_eq!(said.response_id.as_deref(), Some("r"));
        assert_eq!((said.output_index, said.content_index), (Some(1), Some(2)));
    }
    let message = read(&json!({"type": "response.output_audio.delta", "delta": "AQID"}));
    let ServerBody::Said(said) = message.body else {
        panic!("no sound");
    };
    let bytes = said.audio.unwrap().bytes().unwrap();
    assert_eq!(bytes.as_deref(), Some([1, 2, 3].as_slice()));
}

#[test]
fn a_failed_transcription_has_its_error() {
    let message = read(&json!({
        "type": "conversation.item.input_audio_transcription.failed", "item_id": "i",
        "error": {"type": "transcription_error", "code": "audio_unintelligible", "message": "Noise"},
    }));
    assert_eq!(message.kind, Kind::INPUT_TRANSCRIPTION_FAILED);
    let ServerBody::Heard(heard) = message.body else {
        panic!("not heard");
    };
    let error = heard.error.unwrap();
    let error = error.as_error().unwrap();
    assert_eq!(error.message.as_deref(), Some("Noise"));
    assert_eq!(error.error_code.as_deref(), Some("audio_unintelligible"));
}

#[test]
fn a_problem_names_the_message_that_caused_it() {
    let message = read(&json!({
        "type": "error", "error": {"message": "No such item", "event_id": "mine"},
    }));
    assert_eq!(message.kind, Kind::ERROR);
    let ServerBody::Problem(problem) = message.body else {
        panic!("no problem");
    };
    assert_eq!(problem.cause_id.as_deref(), Some("mine"));
    let error = problem.error.unwrap();
    let error = error.as_error().unwrap();
    assert_eq!(error.message.as_deref(), Some("No such item"));
}

#[test]
fn a_complete_answer_has_its_items_and_its_counts() {
    let message = read(&json!({"type": "response.done", "response": {
        "id": "r", "status": "completed",
        "output": [
            {"type": "function_call", "id": "i1", "call_id": "c1", "name": "now", "arguments": "{}"},
            {"type": "message", "id": "i2", "role": "assistant", "content": [
                {"type": "output_audio", "transcript": "It is noon."},
            ]},
        ],
        "usage": {
            "input_tokens": 10, "output_tokens": 5, "total_tokens": 15,
            "input_token_details": {"cached_tokens": 4},
        },
    }}));
    let ServerBody::Response(answer) = message.body else {
        panic!("no answer");
    };
    assert_eq!(answer.status, Some(ResponseStatus::COMPLETED));
    let usage = answer.usage_details.unwrap();
    assert_eq!(usage.get(UsageDetails::TOTAL), Some(15));
    assert_eq!(usage.get(UsageDetails::CACHE_READ), Some(4));
    let [call, words] = answer.items.as_slice() else {
        panic!("{:?}", answer.items);
    };
    assert!(
        matches!(&call.contents[0].kind, ContentKind::FunctionCall(call) if call.name == "now")
    );
    assert_eq!(words.contents[0].as_text(), Some("It is noon."));
    assert_eq!(words.role, Some(Role::ASSISTANT));
}

#[test]
fn a_failed_answer_says_why() {
    let message = read(&json!({"type": "response.done", "response": {
        "id": "r", "status": "failed", "output": [],
        "status_details": {"type": "failed", "error": {"code": "rate_limit", "type": "x"}},
    }}));
    let ServerBody::Response(answer) = message.body else {
        panic!("no answer");
    };
    assert_eq!(answer.status, Some(ResponseStatus::FAILED));
    let error = answer.error.unwrap();
    let code = error.as_error().unwrap().error_code.as_deref();
    assert_eq!(code, Some("rate_limit"));
}

#[test]
fn an_unknown_event_keeps_its_json() {
    for event in [
        json!({"type": "rate_limits.updated", "rate_limits": []}),
        json!({"type": "conversation.item.added", "item": {"type": "new_kind"}}),
        json!({"no": "type"}),
    ] {
        let message = read(&event);
        assert_eq!(message.kind, Kind::RAW);
        assert!(matches!(message.body, ServerBody::Raw));
        assert!(!message.raw.is_empty());
    }
}

#[test]
fn a_call_of_the_service_comes_with_its_result() {
    let message = read(&json!({
        "type": "conversation.item.done",
        "item": {
            "type": "mcp_call", "id": "m1", "name": "search", "server_label": "docs",
            "arguments": "{}", "error": {"type": "http_error", "message": "Not reached"},
        },
    }));
    let ServerBody::Item(item) = message.body else {
        panic!("no item");
    };
    let item = item.item.unwrap();
    let kinds: Vec<_> = item.contents.iter().map(Content::type_name).collect();
    assert_eq!(kinds.len(), 2, "{kinds:?}");
}

/// Two answers can speak at the same time, and the person can have a format of their own.
#[test]
fn each_sound_has_the_format_of_its_answer() {
    let format = |kind: &str| json!({"format": {"type": kind}});
    let answer = |state: &str, id: &str, format: Value| {
        let item = json!({"type": "message", "role": "assistant", "content": [
            {"type": "output_audio", "audio": "AQID"},
        ]});
        let output = if state == "done" {
            json!([item])
        } else {
            json!([])
        };
        json!({"type": format!("response.{state}"), "response": {
            "id": id, "audio": {"output": format}, "output": output,
        }})
    };
    let sound = |id: &str| json!({"type": "response.output_audio.delta", "response_id": id, "delta": "AQID"});
    let person = json!({"type": "conversation.item.added", "item": {
        "type": "message", "role": "user", "content": [{"type": "input_audio", "audio": "AQID"}],
    }});
    let session = json!({
        "input": format("audio/pcma"), "output": {"format": {"type": "audio/pcm", "rate": 24_000}},
    });
    let messages = read_all(&[
        json!({"type": "session.updated", "session": {"type": "realtime", "audio": session}}),
        answer("created", "one", format("audio/pcmu")),
        answer("created", "two", json!({})),
        sound("one"),
        sound("two"),
        person,
        answer("done", "one", json!({})),
        sound("one"),
    ]);
    let formats = messages.iter().filter_map(|message| {
        let content = match &message.body {
            ServerBody::Said(said) => said.audio.as_ref(),
            ServerBody::Item(item) => item.item.as_ref()?.contents.first(),
            ServerBody::Response(answer) => answer.items.first()?.contents.first(),
            _ => None,
        };
        content?.media_type().map(str::to_owned)
    });
    // The last one comes after the end of its answer, so nobody knows its format any more.
    let expected = [
        "audio/pcmu",
        "audio/pcm",
        "audio/pcma",
        "audio/pcmu",
        "audio/pcm",
    ];
    assert_eq!(formats.collect::<Vec<_>>(), expected);
}
