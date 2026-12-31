//! `OpenAIRealtimeClientTests` of .NET.

use agent_framework_core::types::ErrorKind;
use agent_framework_media::realtime::{RealtimeClient as _, RealtimeRequest};
use agent_framework_testkit::{FakeSocket, FakeTransport, HttpReply};

use crate::media::live;
use crate::requests::run;

#[test]
fn create_session_async_cancelled_throws() {
    let service = FakeTransport::new().reply(HttpReply::Socket(FakeSocket::new()));
    let request = RealtimeRequest::default();
    request.call.stop.stop("the person left");
    let opened = run(live(&service).open(request));
    let error = opened.map(|_| ()).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::Cancelled);
    assert_eq!(service.sent().len(), 0);
}
