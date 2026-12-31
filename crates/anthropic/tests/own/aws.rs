//! Amazon Bedrock: its binary stream and its signature.

use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};

use agent_framework_anthropic::client::{
    AnthropicClient, AnthropicClientBuilder, AwsKeys, Bedrock, Environment, aws_keys_from,
};
use agent_framework_anthropic::response::{AnswerContext, Framing, ServiceError, read_events};
use agent_framework_core::types::ErrorKind;
use agent_framework_transport::Body;
use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use bytes::Bytes;
use futures_util::stream;
use serde_json::{Value, json};

use crate::answers::{Read, around, collect, start, text_events};
use crate::requests::{Service, hello, open, run, send, streamed, whole};

fn crc(bytes: &[u8]) -> u32 {
    let mut sum = u32::MAX;
    for byte in bytes {
        sum ^= u32::from(*byte);
        for _ in 0..8 {
            sum = (sum >> 1) ^ (0xEDB8_8320 & (sum & 1).wrapping_neg());
        }
    }
    !sum
}

fn frame(headers: &[(&str, &str)], payload: &Value) -> Vec<u8> {
    let payload = payload.to_string();
    let mut head = Vec::new();
    for (name, value) in headers {
        head.push(u8::try_from(name.len()).unwrap());
        head.extend_from_slice(name.as_bytes());
        head.push(7);
        head.extend_from_slice(&u16::try_from(value.len()).unwrap().to_be_bytes());
        head.extend_from_slice(value.as_bytes());
    }
    let all = u32::try_from(16 + head.len() + payload.len()).unwrap();
    let mut out = all.to_be_bytes().to_vec();
    out.extend_from_slice(&u32::try_from(head.len()).unwrap().to_be_bytes());
    out.extend_from_slice(&crc(&out).to_be_bytes());
    out.extend_from_slice(&head);
    out.extend_from_slice(payload.as_bytes());
    out.extend_from_slice(&crc(&out).to_be_bytes());
    out
}

fn chunk(event: &Value) -> Vec<u8> {
    let headers = [(":event-type", "chunk"), (":message-type", "event")];
    frame(
        &headers,
        &json!({"bytes": STANDARD.encode(event.to_string())}),
    )
}

fn read(body: Vec<u8>, size: usize) -> Read {
    let parts: Vec<_> = body
        .chunks(size)
        .map(|part| Ok(Bytes::copy_from_slice(part)))
        .collect();
    let mut context = AnswerContext::default();
    context.framing = Framing::AwsEventStream;
    let body = Body::stream(stream::iter(parts));
    run(async { collect(read_events(body, context)).await })
}

fn bedrock() -> AnthropicClientBuilder<Bedrock> {
    let builder = AnthropicClient::bedrock().environment(Environment::empty());
    builder.model("eu.claude:0").aws_region("eu-west-1")
}

#[test]
fn a_binary_stream_is_the_same_for_each_cut() {
    let events = around(&text_events(0, "Grüezi"), "end_turn");
    let body: Vec<u8> = events.iter().flat_map(chunk).collect();
    for size in [1, 7, 100, body.len()] {
        let read = read(body.clone(), size);
        assert_eq!(read.answer().text(), "Grüezi", "{size}");
    }
}

#[test]
fn an_exception_inside_of_the_stream_ends_the_answer() {
    let mut body = chunk(&start("msg_1"));
    let headers = [
        (":exception-type", "throttlingException"),
        (":message-type", "exception"),
    ];
    body.extend(frame(&headers, &json!({"message": "slow down"})));
    let read = read(body, 50);
    assert_eq!(read.updates.len(), 1);
    assert_eq!(read.error().kind(), ErrorKind::ChatClient);
    let cause = read.error().downcast_ref::<ServiceError>().unwrap();
    assert_eq!(cause.code.as_deref(), Some("throttlingException"));
    assert_eq!(cause.message.as_deref(), Some("slow down"));
}

#[test]
fn a_changed_byte_is_an_error() {
    let mut body = chunk(&start("msg_1"));
    let mut second = chunk(&json!({"type": "message_stop"}));
    second[40] ^= 1;
    body.extend(second);
    let read = read(body, 1000);
    assert_eq!(read.updates.len(), 1);
    assert_eq!(read.error().kind(), ErrorKind::ChatClientInvalidResponse);
}

/// Bedrock wants the model in the path, and the version and the beta features in the body.
#[test]
fn the_request_has_the_form_of_bedrock() {
    let service = Service::new();
    let own = service.clone();
    let builder = bedrock().aws_access_key("id").aws_secret_key("secret");
    let client = builder.connect_with(|_| Ok(own)).build().unwrap();
    let options = || open(json!({"additional_beta_flags": ["one"]}));
    send(&client, whole(hello(options()))).unwrap();
    // This service answers without events.
    send(&client, streamed(hello(options()))).unwrap_err();
    let requests = service.requests();
    assert_eq!(requests[0].path, "model/eu.claude%3A0/invoke");
    let path = "model/eu.claude%3A0/invoke-with-response-stream";
    assert_eq!(requests[1].path, path);
    assert_eq!(
        requests[1].headers["accept"],
        "application/vnd.amazon.eventstream"
    );
    for (request, body) in requests.iter().zip(service.bodies()) {
        assert_eq!(body["anthropic_version"], "bedrock-2023-05-31");
        assert_eq!(body["anthropic_beta"], json!(["one"]));
        assert_eq!((body.get("model"), body.get("stream")), (None, None));
        assert!(request.headers.contains_key("x-amz-date"));
        assert!(!request.headers.contains_key("anthropic-beta"));
        assert!(request.headers["authorization"].is_sensitive());
    }
}

#[test]
fn the_keys_are_asked_for_each_request() {
    let service = Service::new();
    let own = service.clone();
    let asked = Arc::new(AtomicU32::new(0));
    let count = Arc::clone(&asked);
    let builder = bedrock().credentials(aws_keys_from(move || {
        let number = count.fetch_add(1, Ordering::Relaxed);
        std::future::ready(Ok(AwsKeys::new(format!("id-{number}"), "secret")))
    }));
    let client = builder.connect_with(|_| Ok(own)).build().unwrap();
    assert_eq!(asked.load(Ordering::Relaxed), 0);
    for _ in 0..2 {
        send(&client, whole(hello(<_>::default()))).unwrap();
    }
    for (number, request) in service.requests().iter().enumerate() {
        let value = request.headers["authorization"].to_str().unwrap();
        assert!(value.contains(&format!("Credential=id-{number}/")));
    }
}

#[test]
fn without_keys_no_request_leaves() {
    let failing = aws_keys_from(async || Err("the role is gone".into()));
    for builder in [bedrock(), bedrock().credentials(failing)] {
        let service = Service::new();
        let own = service.clone();
        let client = builder.connect_with(|_| Ok(own)).build().unwrap();
        let error = send(&client, whole(hello(<_>::default()))).unwrap_err();
        assert_eq!(error.kind(), ErrorKind::ChatClientInvalidAuth);
        assert_eq!(service.requests().len(), 0);
    }
    let error = bedrock().aws_access_key("id").build().unwrap_err();
    assert_eq!(error.kind(), ErrorKind::SettingNotFound);
}
