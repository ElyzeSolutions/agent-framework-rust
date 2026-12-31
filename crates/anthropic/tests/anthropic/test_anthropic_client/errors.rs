//! Errors of the service and of the connection.

use agent_framework_core::types::ErrorKind;
use agent_framework_core::{ChatClient, ChatOptions};
use agent_framework_transport::{
    BoxFuture, Transport, TransportError, TransportErrorKind, TransportRequest, TransportResponse,
};
use http::StatusCode;
use serde_json::{Value, json};

use crate::answers::{collect, start, stream};
use crate::requests::{Service, builder, client_of, hello, run, send, streamed, whole};

fn problem(message: &str) -> Value {
    json!({"error": {"message": message}})
}

/// A connection that breaks.
struct Broken;

impl Transport for Broken {
    fn send(
        &self,
        _: TransportRequest,
    ) -> BoxFuture<'_, Result<TransportResponse, TransportError>> {
        let error = TransportError::new(TransportErrorKind::Connect, "connection reset");
        Box::pin(async { Err(error) })
    }
}

#[test]
fn test_inner_get_response_wraps_sdk_errors() {
    for (status, kind) in [
        (401, ErrorKind::ChatClientInvalidAuth),
        (403, ErrorKind::ChatClientInvalidAuth),
        (400, ErrorKind::ChatClientInvalidRequest),
        (500, ErrorKind::ChatClient),
    ] {
        let service = Service::with(StatusCode::from_u16(status).unwrap(), &problem("boom"));
        let error = send(&client_of(&service), whole(hello(ChatOptions::default()))).unwrap_err();
        assert_eq!(error.kind(), kind, "{status}");
        let text = error.to_string();
        assert!(
            text.contains("Anthropic") && text.contains("boom"),
            "{text}"
        );
    }
    let client = builder()
        .model("claude-test")
        .transport(Broken)
        .build()
        .unwrap();
    let error = send(&client, whole(hello(ChatOptions::default()))).unwrap_err();
    assert_eq!(error.kind(), ErrorKind::ChatClient);
    assert!(error.to_string().contains("Anthropic"));
}

#[test]
fn test_inner_get_response_streaming_wraps_sdk_errors() {
    // The service refuses the request.
    let service = Service::with(StatusCode::UNAUTHORIZED, &problem("invalid api key"));
    let answer = client_of(&service).respond(streamed(hello(ChatOptions::default())));
    let read = run(collect(answer));
    assert_eq!(read.updates.len(), 0);
    assert_eq!(read.error().kind(), ErrorKind::ChatClientInvalidAuth);
    assert!(read.error().to_string().contains("Anthropic"));

    // The answer fails after it began.
    let error = json!({"type": "permission_error", "message": "permission denied"});
    let read = stream(&[start("msg_1"), json!({"type": "error", "error": error})]);
    assert_eq!(read.updates.len(), 1);
    assert_eq!(read.error().kind(), ErrorKind::ChatClientInvalidAuth);
    assert!(read.error().to_string().contains("Anthropic"));
}
