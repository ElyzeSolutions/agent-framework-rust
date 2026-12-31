//! `OpenAIRealtimeClientSessionTests` of .NET. A session in Rust is always connected, so the tests open one first.

use std::sync::Arc;

use agent_framework_core::StopToken;
use agent_framework_core::types::ErrorKind;
use agent_framework_media::realtime::{
    ClientMessage, RealtimeClient as _, RealtimeRequest, RealtimeSession,
};
use agent_framework_testkit::{FakeSocket, FakeTransport, HttpReply};

use crate::media::live;
use crate::requests::run;

fn open(socket: &FakeSocket, stop: &StopToken) -> Arc<dyn RealtimeSession> {
    let service = FakeTransport::new().reply(HttpReply::Socket(socket.clone()));
    let mut request = RealtimeRequest::default();
    request.call.stop = stop.clone();
    run(live(&service).open(request)).unwrap()
}

#[test]
fn options_initially_null() {
    let session = open(&FakeSocket::new(), &StopToken::new());
    assert!(session.options().is_none());
}

#[test]
fn dispose_async_can_be_called_multiple_times() {
    let socket = FakeSocket::new();
    let session = open(&socket, &StopToken::new());
    run(session.close()).unwrap();
    run(session.close()).unwrap();
    assert!(socket.is_closed());
}

#[test]
fn send_async_cancelled_token_throws_operation_canceled_exception() {
    let (socket, stop) = (FakeSocket::new(), StopToken::new());
    let session = open(&socket, &stop);
    stop.stop("the person left");
    let error = run(session.send(ClientMessage::commit_audio())).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert_eq!(socket.sent().len(), 0);
}

#[test]
fn send_async_not_connected_throws_invalid_operation_exception() {
    let session = open(&FakeSocket::new(), &StopToken::new());
    run(session.close()).unwrap();
    run(session.send(ClientMessage::commit_audio())).unwrap_err();
}
